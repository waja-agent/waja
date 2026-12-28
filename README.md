# Waja

Waja is a Rust coding agent for the terminal and Mac desktop. A model can run commands in a real shell and read the results. Waja ports the a0lite agent's kernel and its extension hooks.

[Contributors](#contributors)

## Status

The [kernel](docs/p1-results.md) and [Mac app](docs/m1-results.md) have run real tasks with LiteLLM. The browser build uses sample data. The Mac app supports [on-device English and Thai dictation](docs/m2-speech.md) and sends the transcript automatically when you finish speaking.

Verified:

- The offline suite and the gate pass on macOS arm64: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`. No test touches the network unless `WAJA_LIVE=1`.
- A turn with several tool calls runs end to end and resumes, in an offline test (`a_turn_with_several_tool_calls_runs_end_to_end_and_resumes`).
- The `anthropic` and `gemini` providers pass their offline tests.
- Release build, macOS arm64: 5.9 MB binary, about 8.5 MB peak memory and about 6 ms per start for `waja help` (the first start after a build took 0.52 s).
- The gate passes on Linux aarch64 in a container with Rust 1.100.1 (see `docs/p1-results.md`). The desktop voice feature was tested on macOS arm64.

Open:

- `anthropic` and `gemini` are written from the official documentation and tested offline against it. They have not been run against the live API.
- Signing in with ChatGPT and the quota of OpenCode Go are written from the official documentation and tested offline. Neither has been run with a real account yet. The quota of ChatGPT has been read once through a real Codex CLI.
- Work with Claude Code is tested offline with a program that stands for it, and by hand with the real Claude Code 2.1.358 against a pretended API on this computer. It has not been run with a real Claude account yet, so the numbers of that plan have not been seen from a real one either.
- Linux x86_64 has only been run in emulation (Rosetta on a Mac), and the whole gate has not passed there in one run: 1051 tests passed and 22 failed. Of these, 21 pass when nothing else runs beside them, and one showed a fault that is fixed now.
- The gate of `ui/` has not passed on Linux in one run. On aarch64 the 17 tests that failed pass since the fixes and with the packages they need. On x86_64 it has not been run. See `docs/p1-results.md`.

## Build

```bash
cargo build --release -p waja-cli
```

The binary is `target/release/waja`. The toolchain is pinned to Rust 1.100.1 by `rust-toolchain.toml`. Supported: macOS arm64, Linux x86_64 (only run in emulation so far, see Status) and aarch64. There is no Windows support.

Before a commit:

```bash
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## Mac app

Download the macOS arm64 DMG and its SHA256SUMS file from [GitHub Releases](https://github.com/waja-agent/waja/releases/latest). Verify the download with `shasum -a 256 -c SHA256SUMS` in the download folder. Open the image and drag Waja into Applications. The v0.2.7 build is ad hoc signed and has no Apple notarization. macOS may prevent it from opening.

Click the version at the bottom of the sidebar or in **Settings** to open **About Waja**. The Mac app checks public GitHub Releases at launch and every 12 hours. You can also choose **Check for Updates** or read **What’s New**.

In builds with the updater, **Update** downloads the newer stable Apple silicon release, verifies its SHA-256 against GitHub’s asset metadata, checks the app identity, version and code signature, then installs it in place and reopens Waja. Keep Waja in a writable folder. Finish active tasks and send or clear drafts first. The updater waits for a clean shutdown and keeps a backup until the new app launches. If launch fails immediately it attempts to restore and reopen the previous version. Ad hoc builds rely on the GitHub repository and release credentials for authenticity. Team-signed installations also require the same Apple signing team.

For an offline installation and rollback test on macOS, run `ui/scripts/update-test.sh`.

Build on Apple silicon with macOS 15 or later. The app includes `waja`, `waja-update`, `waja-speech` and Waja Control. Run the script from the repository root with the app closed.

```bash
ui/scripts/bundle.sh
open ui/target/Waja.app
```

Build the app icons with Xcode 26 or later. The screens, menu bar and [Icon Composer project](ui/icons/icon.icon) share [Mark.svg](ui/icons/icon.icon/Assets/Mark.svg). macOS selects the icon appearance for Waja and Waja Control. The bundle includes a static ICNS for older systems. Set `WAJA_ICON_BACKGROUND=transparent` when running `ui/scripts/bundle.sh` or `ui/scripts/dmg.sh` to give that fallback a transparent background.

After editing the mark, run `ui/scripts/export-icons.sh` to refresh [Waja.svg](ui/apps/desktop/icons/Waja.svg) and [Waja-transparent.svg](ui/apps/desktop/icons/Waja-transparent.svg). Both follow the browser’s light or dark colour scheme.

Both macOS packaging scripts optimize the bundled Rust executables for size (`opt-level = "s"`) and include English and Thai Chromium interface resources, including their regional variants. The cached Chromium distribution keeps all languages.

To package the app in a ULMO-compressed disk image, run `ui/scripts/dmg.sh` from the repository root. It builds a separate copy, verifies the image and writes the DMG and its SHA-256 checksum to `ui/target/release/`. Packaging uses Python 3 to collect dependency notices.

The script uses an ad-hoc signature by default. Set `WAJA_SIGN` to a local signing identity to sign the app and its helpers with the hardened runtime. The app and CLI share the same Waja home. The [Rune](https://github.com/anomalyco/rune) interface runs a separate `waja --isolated pipe 2` process per active chat. The app leaves `SSH_AUTH_SOCK` out of its environment, so the shell cannot use keys from your SSH agent.

Waja starts in English. Choose **English** or **ไทย** under **Settings → Language** or during setup. Waja saves this choice on your Mac. Switching languages leaves your drafts, existing conversations and voice model unchanged. If the desktop control panel or embedded browser is already open, close and reopen that panel to refresh its labels.

1. Launch Waja to open the main window. It fills the available desktop on first use and remembers later changes to size and position. Select a provider, model and working folder. Enter a key in the app if needed.
2. Type a task and press Enter. Read the command and working folder before approving it. Choose **Allow once** to allow a single request. You can also use Tab and Enter to choose a button. Enter in a text field never approves a command. [Four modes](#chat-permissions) decide what is asked. See [what the model can reach](#what-the-model-can-reach).
3. Open the full window for chat history, settings and pending questions. Closing the window leaves Waja running in the background. An app signed with a certificate can also go on with its chats and scheduled work after you quit it, see [the keeper](docs/waja-harness.md#13-ตัวดูแลงาน). The island appears during tasks and hides when idle. Choose **Quick panel** from the Waja menu bar icon to open it on demand, or **Quit** to end the app.
4. To continue in a terminal, open the chat menu and choose **Open in Terminal** and **Copy command**. Review the copied command and paste it in a terminal. It changes to the chat folder and resumes the same chat. **The terminal runs commands without asking for approval.**

### Projects and questions

The sidebar groups chats by working folder. Click **+** beside a project name to start a **New chat in project** without moving any existing draft. Click the name itself to collapse or expand the group. Hover over a project to see its path. Use the sliders beside **Projects** to switch between folders and a single list of recent chats.

The model names a new chat in English after its first message, whatever language you write in. It does this in a separate request without tools that uses provider tokens. A name you give is never replaced.

A file that a finished answer names in inline code, such as `chat.rs:12`, becomes a link when the file exists. Waja looks for the exact path first, then for a file of the project that ends with that name. Press it to view the file with its line numbers in the right pane. If several files share the name, choose one there. The view is read-only and shows text files up to 512 KB. Use the folder button to show the file in Finder. The search skips hidden folders, links, `node_modules` and `target`, and does not run when the working folder contains your home folder.

When the lead agent needs a decision it can use `ask_user` in the chat window. Click an option or press its number while outside the answer field. Some questions allow multiple selections. You can type a separate answer or add details to your selection. Press **Send** to continue, or **×** to skip the question. When it asks several things at once, a mark for each stands beside the question. Press **Next** or a mark to go from one to another. The answers are sent together at the end. Your chat draft stays separate. To return to a pending question, open **Needs attention** and select the chat.

A recommendation is never selected automatically. Answering a question grants no tool permissions. The agent cannot open a choice card in `dontAsk` mode or when prompts are disabled.

### Desktop settings in this source build

**Appearance** starts in **System** mode. Choose **Light** or **Dark** to keep that choice across launches. Select **System** again to follow the OS.

**Pairing** opens a separate Waja chat in your phone’s browser. The default mode uses a private IPv4 address on your local network. Use a trusted home network only. HTTP leaves messages and session credentials unencrypted on that network. For HTTPS or access across networks, enable the optional [Tailscale Serve](https://tailscale.com/docs/reference/tailscale-cli/serve) mode with both devices on the same tailnet.

1. Connect both devices to the same Wi-Fi. Configure a working folder, provider and model in Waja. Open **Settings → Pairing → Pair device** and allow local network access if prompted.
2. Scan the QR code with the phone camera and open the link. **Copy link** works for another browser. Keep the link private. It expires in five minutes and works once. **Refresh** invalidates the old invitation.
3. Compare the four digits on both screens and choose **Allow** on the computer only if they match. Otherwise choose **Reject**.
4. Send a message from the phone. The companion uses your configured model in the chosen working folder. It cannot browse old conversations or approve tool requests.

Close the invitation to cancel it. **Disconnect**, switching off **Remote access**, quitting Waja or 30 minutes without a message ends the session. **Keep screen active** prevents display sleep on macOS. If the phone cannot open the link, check local network permissions, the computer’s firewall and whether the Wi-Fi isolates devices from each other.

In the bundled Mac app, **Settings → Browser** imports bookmarks from a Chrome or Edge profile, Safari’s Bookmarks.plist, or a file you select. Choose Waja to load a previously exported bookmarks file. If macOS restricts access to a profile, choose an exported HTML, JSON or plist file instead. Waja imports HTTP and HTTPS links and titles, skips duplicates, and leaves cookies, passwords and browsing history in the source browser. The limit is 16 MB per file and 10,000 saved links. Use **Manage** or **Bookmarks** in the browser menu to search, open or remove them.

### Desktop control on macOS

Choose **Quick panel** from the Waja menu bar icon and click **Desktop control**, or press **Control + Option + D**. Drag the six dots to move the control bar. For typed commands, press ↑ or Return. Click the waveform once to speak in English, Thai or both. The task starts automatically when you finish speaking. Press Esc to cancel. Screen sharing and action approvals still apply.

- On first use, [Screen control permissions](docs/desktop-control/setup.png) lists the macOS permissions. Click **Allow** for each one you want to grant. Screen Recording alone enables pointing. Add Accessibility for clicks, dragging and typing. Microphone is optional. The panel checks for changes and returns if required access is lost. Reopen it from **Permissions…** in the control bar menu.
- Click **Try Practice** in setup or open the menu at the top of the bar and choose **Practice** for an offline [seat picker](docs/desktop-control/practice.png). Try `คลิก A4 แล้วคลิก A5` or `Three seats in row C`. On [Poster](docs/desktop-control/poster.png), try `เปลี่ยนโปสเตอร์เป็นสีเหลือง วันที่ 24 สิงหาคม แล้วลากสติกเกอร์ไปบนแผ่นเสียง`. These examples use local rules. Rave plays a short loop. Export PDF opens a save dialog.
- Use **Choose target app** (overlapping windows) to bring a running app forward and require it to stay in front. Choose **Use frontmost app** to remove that restriction. Select a small region containing only the target. Other windows overlapping that region can appear in the image.
- **Local OCR** reads visible labels on the Mac. Choose a display or drag a region and use exact names such as `คลิก Settings แล้วคลิก Appearance`, `ชี้ Save`, `ลาก A ไป B` or `find then type "Sunset Ridge"`. Recognition depends on the text and languages supported by Vision. Ambiguous matches stop the task.
- **Single** asks Waja's configured vision model for the next step. **Dual** sends two requests to the same model with separate prompts. Review the first image and app name before sharing. Switching apps or changing the detected window stops sharing. Resuming after takeover requires a new preview. Each request includes the current screenshot of the selected region, the command and recent actions. Each task runs for up to 12 steps. Check for private information before starting. A local text match can resolve a location disagreement after [manual review](docs/desktop-control/review.png). Other disagreements stop execution.
- Screen Recording is needed to read other apps, Accessibility to control them and Microphone for dictation. Practice with text needs none of these. The selected region limits screenshots and pointer coordinates. **Keys and text go to the focused app**. Check the application, field, blue target and text before approving. Screen changes can invalidate a proposal. Leave confirmation on for sensitive work.
- Choose **Point only** to see the first target without clicking or typing. **Smart** permits automatic practice clicks and a small set of explicitly requested, uniquely matched navigation labels. It cannot verify what an app will do when clicked. Move your mouse away from the panel during work to take over, or press Stop. Press Esc to interrupt and twice in one second to exit. Global Esc requires Accessibility.

Open the [browser test board](docs/desktop-control/check.html) locally in Chrome and crop to the board. Try `คลิก START แล้วคลิกช่องข้อความภาษาไทย แล้วพิมพ์ สวัสดีครับ` and `ลาก GOLD ไป DROP`. Check the click count, exact text and drop result on the page. RESET clears the board.

Run `ui/scripts/control-test.sh` on Apple silicon for the offline controller tests. Pass an existing absolute directory as the first argument to save panel snapshots there. After building the app, `WAJA_LIVE=1 ui/scripts/control-test.sh` also makes two pairs of vision requests with synthetic seat maps using the provider configured in the Waja home. This can incur API charges.

### Chat workspace

During a [longer task](ui/shots/window-plan-dark.png) the chat reads as an account of the work. Waja says what it found and what it does next, and between these notes each row tells in a few words what was done, such as **Line up every microphone press with the permission question** or **Edited 3 files +6 -3**. Click a row to see the commands, output and status. The words come from the model. The approval card always shows the command itself.

For a task of three or more steps the model writes a plan. The card above the last row shows which steps are done, running or still to do. The card goes away when all of them are done or the turn ends. Set `"todo": false` in the config to turn plans off.

A turn that changed files ends with [a card of these files](ui/shots/window-changed-dark.png). **View changes**, or a click on a file, shows the changed lines [beside the chat](ui/shots/window-changes-dark.png). **Undo** puts the files back as they were before the turn, and **Redo** changes them again. Undo refuses, and touches nothing, when one of the files was changed since. It covers what the file tools did. What a command did to files is not known, so the card then says that some changes may not be listed. After an undo in the running session the model is told of it with your next message.

The last row shows what runs now and how long the turn has taken. Click it to see the command. Waiting for a shell result does not count as another command.

A [**Thought**](ui/shots/window-thinks-dark.png) row shows where the model reasoned before it answered or used a tool, with the latest heading of that reasoning beside it. Click it to read the text. It appears only when the provider sends its reasoning. Waja saves that text with the chat, as it did before, and never puts it into an answer, the log or a paired phone. The words of whatever is running shimmer until it ends. Turn on **Reduce Motion** in macOS to keep them still.

**Stop** marks interrupted steps as **Stopped** and keeps any output already received. **Continue** resumes the conversation. A command that returned an error still shows **Failed**.

When the agent finishes, [**Worked for …**](ui/shots/window-recap-dark.png) folds the activity above the final answer. Click it to [review the steps](ui/shots/window-log-dark.png). If you scrolled up to read, the activity stays open. Older conversations without timing data show **Work details**.

Click the model, elapsed time and **tok/s** under an answer to inspect that turn. Click the counter at the top right for the [Context panel](ui/shots/window-context-dark.png) across the chat. A map shows [what fills the last request](ui/shots/window-context-part-dark.png): thinking, commands, files, messages, skills, tools and rules. Click a part to pick it out and to list the largest things in it. Switch the chart between Added, Total and Cache to see every lead request of the chat. [**Raw**](ui/shots/window-context-raw-dark.png) shows the last request piece by piece in the order in which it was sent, with the text of each. The button beside it saves the numbers as JSON.

- **Context** shows the latest lead input against the capacity advertised by the provider. The split into parts is an estimate from the size of each text, with a fixed weight for each image. If it is too high it is scaled down to the count of the provider, and if it is too low the rest shows as **Unattributed**. The tick on the bar is where Waja summarizes the chat. Cache hit is the fraction of input tokens served from cache across lead requests reporting both counts.
- **Session total** sums input and output for recorded requests, including workers, corrections, reviews and permission checks. Repeated context counts again on each call. Cached input and reasoning output are already included. A dash indicates missing data and ≥ marks a partial total.
- **Speed** divides generated tokens by time spent streaming, using full request time for buffered replies and hidden reasoning. The footer measures the lead. Team rows combine generation times across calls, including each worker’s reviews. The elapsed time under the answer also includes tool execution and waits.
- Expand an agent to see model calls and requested tool names. A request may have been denied. Check the activity log for execution status. Only completed turns with a saved answer retain these metrics after reopening.

Waja automatically summarizes older exchanges when the next request reaches **85% of the context window** by default. In the desktop app, open [**Settings**](ui/shots/window-settings-dark.png) and set **Auto-compact at** to a whole percentage from 1 to 100. Use the presets on wide screens or adjust by one point with **−** and **+**. The app saves this preference for future messages across chats. Changing it leaves any running request alone. Waja keeps the current request, recent exchanges and system instructions. It can also retry after a context overflow.

To summarize now, wait for a reply and select [**+ → Compact Context**](ui/shots/window-add-dark.png). Your draft and attachments stay in the composer. Waja [shows progress in chat](ui/shots/window-compacting-dark.png) and marks the result as **Context compacted** or [**Context automatically compacted**](ui/shots/window-compacted-dark.png). It skips a manual request when there is too little new text and keeps the current context if the summary would be longer. The original transcript stays available. Saved chats keep a separate `context-summary.json` for resuming. The checkpoint records up to 20 background terminals and 20 workers, with job IDs and status. Waja compares them with live jobs on each request. A reused terminal number does not revive an earlier job. `no_longer_active` means Waja can no longer track the job and cannot infer its exit status.

Summaries use the selected model, and a tool it calls does not run. When the last reply shows that the provider cached the request within the past five minutes, Waja asks for the summary behind that same request so the cached part is billed at the cache rate. Otherwise, or if that brings no usable summary, it sends the shortened text of the conversation without tools. The extra calls may incur charges. Look for **Context summary** among the calls of the agent in the Context panel. The input gauge updates on the next reply.

The trigger uses the last reported input count plus estimated additions, or a local estimate when counts are unavailable. Set `context_window` to a positive token limit in Waja's config to override the model capacity. Without a client hint, Waja looks up capacity in the provider's model list as the chat grows and falls back to 32,768 tokens if unavailable. A very large individual request or attachment may still exceed the window. Summaries can omit details, especially from large outputs and old images.

In a wide window, choose [Agents](ui/shots/window-agents-dark.png) for one assistant or [Create team](ui/shots/window-team-dark.png) for a team. Add the task below the editable team line and press **Send**. The choice applies to this message. Removing the team line leaves an ordinary chat message. [Marketplace](ui/shots/window-market-apps-dark.png) connects apps such as Notion and Linear, and sets for each of their tools whether agents may use it, ask first, or not see it at all. It also adds [agents](ui/shots/window-market-agents-dark.png) and [skills](ui/shots/window-market-skills-dark.png) from a link to GitHub or a folder, and [shows every file](ui/shots/window-market-review-dark.png) before anything is installed. That check does not tell whether the instructions in them are good: read them first. A new chat shows eight example tasks. Under **Appearance** you can change the theme and hide the chat wallpaper. Appearance choices last until the app quits.

A [**room**](ui/shots/window-room-dark.png) is one folder and one board for up to eight agents. Call them with `@`; whoever is the lead answers when you call nobody. Agents may ask each other, and only your words count as a request at the approval gate. [**Room settings**](ui/shots/window-room-settings-dark.png) open beside the board: instructions for every agent of the room, what happens when one does not answer, how many work at once, who may use the browser, more folders and the members. A room can keep a [memory](ui/shots/window-room-settings-notes-dark.png): a note that an agent proposes reaches no prompt until you keep it. [Messages at a time you set](ui/shots/window-room-settings-routines-dark.png) come to the board by themselves, with the rights of your last message there. In the browser of a room an agent opens only an address from your own message, or a local server you asked it to run.

Open the [+ menu](ui/shots/window-add-dark.png) for quick prompts, pictures and files, or drop files onto the chat. Review the list and remove unwanted items before pressing Send. Waja reads up to 8 regular files on submission (8 MiB total, including up to 256 KiB of UTF-8 text). It sends text and PNG, JPEG, GIF or WebP images to the provider as part of the chat and keeps them in the conversation history. Images require a compatible model. Other binary files are referenced by local path, which the provider will see. Only attach material you intend to share.

The [mode menu](ui/shots/window-modes-light.png) next to **+** also opens the team picker and Swarm settings. Each open chat remembers its mode. Messages queued with a different mode start a separate turn.

- **Build** uses the usual tools and approvals. This is the default.
- **Plan** allows the built-in `read`, `glob` and `grep` tools in the workspace. The client can also enable `ask_user`. A Plan request starts no workers, even with a team header. Switch to Build to make changes.
- **Goal** checks a proposed final answer against the objective, visible conversation and tool results. The same model reviews it in a separate request with no tools. Only the accepted answer or a pause reason is published. Each review adds model usage, recorded as `review`. The team leader owns the goal. Workers retain their own existing reviews.

### Workspace tools

See the [Waja agent guide (ภาษาไทย)](docs/waja-harness.md) for role commands, job recovery, model settings, typed programs, project prompts and optional memory, session, search and MCP integrations.

Waja builds the model’s tool guidance from the [schemas](crates/ext/src/tools.rs) available for each request. Switching modes, resuming a chat or compacting context refreshes that guidance. Tool permissions still apply to every call.

- **Read and search** with `read`, `glob` and `grep`. Paths are relative to the working folder or absolute. Files [outside the project](#working-without-interruptions) can be reached in every mode of the picker, where Manual and Accept edits ask you for each call. `read` numbers lines from 1. Use `offset` and `limit` to page. `glob` understands `*`, `?` and `**`. `grep` takes a regular expression and an optional `include` glob. Search skips hidden paths, links, protected names, `node_modules` and `target`, with limits of 20,000 entries, 32 MiB of text and 1,000 results.
- **Follow nested instructions.** After a successful `read`, Waja checks the file's parent directories up to the working folder. It includes personal instructions and each trusted directory's `.waja/AGENTS.md` and `AGENTS.md` for that subtree, up to 512 KiB in total. To trust a nested directory, run `waja trust only <absolute-folder>` from inside it. Waja remembers the directories in that chat, checks trust again, and sends changed sections. Shell commands do not trigger discovery.
- **Change files** with `write`, `edit` or `patch`. The file tools handle regular UTF-8 text up to 1 MiB. Read the current version before overwriting an existing file with `write`. For `edit`, supply unique `old_text` and `new_text`, or specify `replace_all`. Use `*** Begin Patch`, `*** Add File: path`, `*** Update File: path` with exact `@@` hunks, `*** Delete File: path` and `*** End Patch` for up to 16 files.
- **Undo file contents.** Each successful native change returns a snapshot ID. Changes during one agent turn share a turn ID, including calls inside `execute`. Use `/revert` to list recent snapshots, `/revert preview <id>` to see the diff and `/revert <id>` to restore one. For a whole turn use `/revert preview turn <turn_id>` and `/revert turn <turn_id>`. The `revert` tool accepts either `id` or `turn_id`, with optional `preview: true` for a read-only diff. The model can use `revert` under the active permissions. Waja checks all affected files for later changes first. Undo creates a new snapshot. This covers native file operations in the same chat and workspace. Shell effects, file metadata, directories and chat history are outside the snapshot.
- **Recover long results.** Results above 20,000 characters, 2,000 lines or 50 KiB include a preview and a private ID when storage succeeds. Use `read_output` with `id`, zero-based character `offset`, `limit` or a literal `query`. The Goal reviewer can ask the agent to retrieve missing evidence. Captures over 4 MiB can lose the middle. Saved chats keep up to 32 recent captures. Access expires after seven days and the next save clears expired files. Unsaved sessions use temporary storage. Avoid printing secrets. Common credential dumps are withheld, but filtering cannot recognize all secrets.
- **Repair input before approval.** Waja accepts unambiguous aliases such as `Bash` and `read_file`, double-encoded JSON, and string forms of booleans and integers. It uses the normalized call for the step, approval and execution. Conflicting aliases and unsupported shell working directories fail without running the command.
- **Find earlier conversations.** `session_search` takes a literal `query` and an optional `limit` of up to 20 matches. `session_read` accepts a `chat_id` and one-based `message` number from a hit and an optional zero-based character `offset`. Search covers earlier saved chats in the same canonical working directory, scanning up to 256 recent transcripts and 64 MiB in total, with an 8 MiB limit per transcript. Waja excludes worker chats, system messages and tool results. Excerpts go to the model as untrusted data. Filtering cannot detect every secret.
- **Remember explicit notes.** In a terminal session use `/memory set language Thai`, `/memory list` and `/memory forget language`. Add `global` before the action to share a note across workspaces. Project scope uses the canonical working folder. Waja stores notes in plain JSON under `WAJA_HOME/memory` and includes them in future prompts, up to 8 KiB per scope. Only save information suitable for the selected model provider. The `memory` tool exposes the same actions. A note grants no permissions.
- **MCP** connects to a configured local process or a remote HTTP/SSE service. Use `/mcp list` and `/mcp auth <server>` in the CLI. CLI processes using the same Waja installation and home can share matching revision `2026-07-28` connections through a private local host. Set `WAJA_MCP_POOL=0` to keep connections in the current process. Legacy sessions stay separate. See the [MCP and JavaScript guide](docs/waja-harness.md) for server configuration, OAuth, allowed origins and resource limits.
- **Structured answers** use `/structured {"type":"object","required":["id"]} Return the id as JSON`. Waja checks the result before showing it and requests up to two repairs by default. Bundled JSON Schema references are resolved offline.
- **Code Mode** accepts JavaScript in `execute.code` or up to eight ordered calls in `execute.steps`. In JavaScript, use `await search({query:"read"})` for tool signatures and `await Bun.file("meta.json").json()` for a workspace JSON file. Each script runs in psychoscript with acorn inside QuickJS. The CLI includes both JavaScript dependencies. Full mode offers permission-checked background jobs, file streams, binary data and resumable REPL programs. Foreground and background cells in a REPL share bindings and closures. Each runs until it finishes or awaits a tool. While it waits, other cells can update the same objects. VM snapshots retain all suspended cells without replaying earlier code. Use `/jobs` and `wait` to resume a suspended job in the original chat. With snapshots enabled in a saved chat, each terminal has its own PTY owner. Resume the same chat, workspace and permissions to answer a prompt or continue in the same shell. Idle owners expire after 30 minutes. If the supervisor exits, reconnect to the same PTY and running program. While supervised, a crashed Bash or PTY process is replaced from the last saved prompt. After a reboot, the next call starts a new Bash with the saved directory and eligible scalar variables. Programs and pending input in a dead process cannot be revived. Approved HTTP and web search calls, and MCP calls to a remote or shared server, can also finish after the CLI exits. A local server stays with the chat, so what one call did, such as opening a page, is there for the next. `Bun.sleep` and `setTimeout` let a script wait. When a worker dies, Waja checks saved results before resuming. For services that expose a compatible HTTP status URL or read-only MCP lookup, `wait` can discover the result without a per-service recovery rule. See [recovery and cancellation](docs/waja-harness.md#6-code-mode-และ-schema) for shell result files, HTTP and MCP result lookups, safe read retries, opt-in HTTP deduplication and `/jobs resolve`. Checkpoints may include code, input and tool results. Set `code_mode.snapshots` to `false` to disable them. The examples below use the ordered form. Each child has its own permission check. A failed, blocked or unfinished step stops the sequence. Earlier successful changes remain. Reference a prior result with `{"$ref":"name"}` in a non-terminal argument. Set a step’s `format` to `json` for a whole JSON `read`, or `lines` for a `glob` or `grep` array. Select fields with a path of keys and zero-based indices. The optional `type` checks the selected JSON value. For example, this program checks the integer before running the write and returns just the revision.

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

### Goal verification

Choose **Goal** for the request, or run `/goal <objective>` in a terminal session. The reviewer may accept the result, identify a missing step, report a blocker, pause or wait for a specific background terminal. Waja checks that the terminal exists. Every new action goes through the usual permissions. The model can still misjudge evidence, especially if a long result was clipped or the necessary information is in an image. The reviewer sees text, not binary attachments.

A goal pauses after three consecutive reviews without progress, at 50 verification rounds or after waiting 30 minutes for a background job. A malformed verdict gets one retry. An attempted tool call from the reviewer cannot run. Stop interrupts the current turn. New requests during a goal get their own turn and invalidate the previous goal's pending verdict. A saved chat retains one unfinished goal. Opening it does not resume work automatically. Starting another goal replaces the previous one.

In a terminal session use `/goal` to see the current goal, `/goal pause` to interrupt it, `/goal resume` to continue with a fresh review budget or `/goal clear` to forget it. In desktop chat use Stop, then send `/goal resume` in **Build** to resume the last unfinished goal. Existing tool approvals for a previous turn do not carry over.

### Model prompts and handoffs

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

[Profiles](assets/prompts/models) include `gpt`, `gpt-6.2`, `gpt-astra`, `gpt-astra-6.3`, `anthropic`, `kimi`, `meta`, `meta-ember`, `trinity`, `gemini`, `qwen` and `local`. Muse Ember gets both Meta files. Override a profile in `prompts/models/<profile>.md` under a trusted config root. Use `none` to disable guidance for one model.

LiteLLM deployment `agilis-1` automatically uses the `qwen` profile with Qwen4 guidance. Set `"provider": "litellm"` and `"model": "agilis-1"`. The model ID sent to the proxy remains `agilis-1`. With a custom system prompt, opt in through `"model_profiles": {"litellm/agilis-1": "qwen"}`.

Manual and automatic compaction use the [handoff template](assets/prompts/compaction.md). The summary covers the objective, requirements, decisions, completed, active and blocked work, next actions, files and important context. Keep the headings in order when customizing it. Waja retries a malformed handoff once, then fails without overwriting the earlier checkpoint. Running background terminal IDs come from Waja when it builds the next request. Older saved summaries remain readable.

Waja uses [goal prompts](assets/prompts/goal), [model profiles](assets/prompts/models) and [structured handoffs](crates/ext/src/agent/compaction.rs).

The [model picker](ui/shots/window-picker-light.png) lists models from the configured provider. Choose a model for the current chat without changing the saved default. **More models** includes additional models and setup. Workers inherit the selection. Queued messages with different model settings start separate turns.

For Chat Completions and the models of your ChatGPT plan, **Effort** offers Auto (use the provider default), Low, Medium, High and Extra (`xhigh`). New chats go on with the effort last chosen for the model. **Fast mode** requests priority service and may cost more; a ChatGPT plan has none. Providers may ignore or reject unsupported options.

[Command groups](ui/shots/window-steps-dark.png) start collapsed. Expand a group to see its steps, then select one step to see its input and output. A group of one described command opens to both at once.

The [split button](ui/shots/window-browser-dark.png) opens or folds the right pane. Drag either divider to resize, or drag toward its outside edge to fold. The sidebar starts at 236 points (minimum 216). The right pane starts at 42% of available width (360–530 points for Files and Browser). Expand fills the Waja window. Use Restore to return to the split, or Escape when focus is in Waja. Closing with × ends the browser view.

In the macOS bundle, click an HTTP(S) link in chat or ask for a website, for example `เปิดเว็บ https://example.com`. For `run the web app`, the agent is instructed to verify the server first and return the actual loopback URL. The active chat previews it when the answer finishes. Terminal output and restored messages do not trigger navigation.

Select files and click a name to add its path to the draft. This action does not upload the file. In the macOS bundle, choose **เบราว์เซอร์**, enter an HTTP or HTTPS address and press Return. Chromium runs inside the pane. Use the arrows, reload, or the external-browser button. A website has no bridge to the agent or its approvals. The web demo and unbundled builds use the system browser.

The macOS arm64 bundle downloads a pinned [CEF distribution](https://cef-builds.spotifycdn.com/index.html), verifies the archive, and signs the framework, browser module and sandbox helpers. The runtime checks the C API hash. Run `ui/scripts/cef-smoke.sh ui/target/Waja.app` to test the packaged engine against two loopback pages using a temporary copy. The shared UI has a single Rune native slot. If Rune changes its macOS container class, check the adapter in `ui/apps/desktop/Browser.m` before updating the pin.

### Team turns

In **Agents → Create team**, [Dynamic Swarm](ui/shots/window-swarm-dark.png) prepares an editable message. The options stay selected while the window is open. Review the task and press **Send**. The terminal accepts the same format.

```text
@team Auto Developer Researcher Reviewer agents=8 depth=4 budget=32 worktree=auto
Review this project and suggest improvements without editing files.
```

Thai commands also work in either interface language.

```text
@ทีม อัตโนมัติ นักพัฒนา นักวิจัย ผู้ตรวจสอบ agents=8 depth=4 budget=32 worktree=auto
ตรวจโปรเจกต์นี้และสรุปจุดที่ควรปรับ โดยยังไม่แก้ไฟล์
```

- **Auto** (อัตโนมัติ) lets the leader choose scoped assignments with `delegate` and `delegate_many`. A role can run several independent tasks. **Parallel** (พร้อมกัน) starts one task per worker role. **Sequential** (ทีละคน) runs one at a time. The leader coordinates the selected workers.
- The team stays with its chat. For your next messages, which need no `@team` line, the leader can call the same members again with a new budget. No worker starts by itself then: the leader does small things alone and hands work out when you ask for the team or when the work has independent parts. A new `@team` line changes the team, and a new chat has none.
- A team that was stopped or could not start keeps your message in the chat. **Continue** or **Retry** sends the team out again, with a new budget. The leader calls `delegate` and `delegate_many` directly, also with `code_mode.full`.
- `agents=1–32` caps active workers across all levels. The default is 4. A parent waiting for children releases its slot and resumes with their reports. A reported rate or resource limit can reduce concurrency for the rest of the turn.
- `depth=3–5` counts the first workers as level 1. The default is 3. `budget=1–128` caps total worker assignments in the turn, including follow-ups. The UI offers 16, 32 (default), 64 and 128. Each assignment may make several billable model calls.
- To require a specific depth on one branch, ask the leader to set `required_depth` on that assignment. For example, “Set `required_depth=5` on the last task only.” This needs at least 36 assignments for 32 initial workers with one branch continuing to level 5. Choose a budget of 64 in the UI. The supervisor checks actual child calls, gives one reminder for a missing handoff, and fails an incomplete chain. Expand the batch result to compare `required_depth`, `reached_depth` and `ok` for each task.
- The supervisor reviews each worker and sub-agent answer before returning a successful report. For a single integer calculation such as `คำนวณ 100 + 3 ตอบเลขเท่านั้น`, it checks the exact result locally. Other tasks use the configured model in a fresh, tool-free conversation with just the assignment and answer. Model review can miss mistakes and cannot independently inspect files. It is told which files changed in the worker’s copy. An inconclusive, malformed, timed-out (120 seconds), or oversized review input fails closed. The leader still gets the answer, marked as unverified.
- A wrong, incomplete or incorrectly formatted answer goes back to the same worker for up to two corrections. Each revision is checked again. Corrections keep the worker slot and its copy, with tools disabled. Review and correction calls can incur API charges but do not consume additional assignments. Batch receipts include `verification` and `corrections`. A failed required child prevents a successful chain.
- From two workers on, the chat shows the team in one card in place of a line for each. [Agent Office](ui/shots/window-office-light.png) seats each role in its own corner. A worker walks to the review room while its answer is checked, waits at the door when it needs your approval and rests in the café when it is done. [Agent Monitor](ui/shots/window-monitor-light.png) shows what each worker spent its time on. Click a worker for its task, its report and the way to the dashboard. Switch at the top of the card or in **Settings → Appearance** (ตั้งค่า → รูปลักษณ์), which also has a plain [list](ui/shots/window-settings-look-light.png). Nobody walks when the system asks for reduced motion.
- Each team keeps [its card](ui/shots/window-teams-dark.png) where it worked, also after the app was closed. The last one stays open. Those before it are folded to one line: click the line to open it. The chat keeps the task, the report, the review and the times of every worker in `teams.jsonl`. For a team from before this file the card is made from the reports to the leader, without times, and a team that a script called has none.
- Open [Swarm Dashboard](ui/shots/window-dashboard-light.png) from the sidebar or the branching icon in a team chat for the same team on a page of its own. Its three views are switched at the top right: Agent Office with the lanes of all workers below it, [Agent Monitor](ui/shots/window-dashboard-monitor-light.png) with one scale of time, and [Workflow](ui/shots/window-dashboard-workflow-light.png) (สายงาน), which shows who delegated each job. The view chosen here does not change the card in the chat. Blue is work, purple a review, orange a correction and amber a wait. Green marks completion, red a failure.
- The counts at the top (**เสร็จ**, **รอ**, **ทำอยู่** and so on) pick out the workers of one state. Press the same count again to see everyone. The office keeps the others there, but pale, and the workflow keeps the ancestors of a match.
- Click a worker for its assignment, its report, its review and corrections, how long each thing took and its parent chain. A long story begins with its last eight things. When requests wait for you, the button at the top says how many and leads to them in the chat. Otherwise it is **กลับแชท**.
- In the workflow, drag the background or pan with two fingers. Pinch, use the mouse wheel or press **−** and **+** to zoom. **โฟกัส** centers the selected job and **พอดีจอ** fits the visible graph. **ดูตัวอย่าง 32 ตัว** on the empty page is an offline, interactive sample of all three views.
- The dashboard tracks the current turn of the selected chat. Between turns it shows the last team, and **Details** (รายละเอียด) on the card of an earlier team shows that one. The supervisor sends an additive protocol v2 `agent` message per phase, keyed to its own `step.id`. A missing parent means Waja at L0. Numbers are step IDs, so they may skip and exceed 32. Counts include admitted assignments across levels, including parents waiting for a child. Only processing slots are capped at 32.
- With `worktree=auto` or `required` each assignment gets its own copy of the project under `WAJA_HOME/worktrees`, made when the worker starts and with your uncommitted edits in it. In a Git repository with a commit the copy is a detached worktree, without ignored files. Any other folder is cloned. On APFS a clone shares its contents with the original. Where the disk cannot share them, folders up to 64 MB are copied. A folder that holds more than 100,000 files or `WAJA_HOME` itself gets no copies. A leader that is an agent which may only read makes none either, as its workers may change nothing.
- When copies cannot be made, `auto` runs one worker at a time in the folder itself, and `required` stops with the reason. Outside Git, `auto` with a single active worker also uses the folder itself. `shared` lets all workers edit the original folder and risks overwrites.
- Nothing that a worker changed in a copy is in the project until the leader calls `land` for its step. The approval lists the files. Changes land as uncommitted edits, merged with what the project got meanwhile. If the same lines changed, nothing of that worker is written and the copy stays. `/revert` takes a landing back like any other edit. Hidden and protected files, links and files over 1 MiB are not landed, and the result names them.
- A copy is removed once its changes have landed or when there are none. Commits, ignored build products and changes that did not land keep it, and the worker step shows its path. In a cloned folder `node_modules`, `.venv` and `__pycache__` do not count as changes. A copy is no sandbox for commands.
- A worker follows the `AGENTS.md` and `.waja` of a project that you trust in its copy too, as long as it runs.
- Each assignment has its own Waja process, chat history and permissions. The parent forwards approval questions. Stop cancels queued and active work. Worker transcripts link to their immediate parent through `parent_chat` and stay out of `query chats`.

Existing **พร้อมกัน** and **ทีละคน** drafts with no options retain their previous limits and shared folder.

### Chat permissions

The picker has four modes: **Manual**, **Accept edits**, **Auto** and **Full access**.

#### Full access

Select **Full access** in chat or in **Settings → Permissions** and confirm once. Waja then runs every command and reads, writes or deletes any file without permission prompts or approval checks, inside and outside the project, unless one of your [permission rules](#permission-rules) denies it or asks first. The desktop app remembers the choice after a restart and does not ask again. It applies to new messages in all chats and their workers. Running and queued tasks keep their original permissions, except the task you confirm it for. Choose another mode to turn it off. The agent can still ask what you want when a decision is yours. A tool of an app that is set to ask first in the Marketplace still asks. A terminal command can change that setting, and Full access lets such a command through.

**Risk of data loss or disclosure.** The agent and its workers can run arbitrary programs, send data and read, overwrite or delete any file your account can access, including outside the project. Only use this in an environment you trust. System permissions, command failures, cancellation and separate Waja Control confirmations still apply.

กด **Full access** ในแชท หรือไปที่ **ตั้งค่า → การขออนุญาต** แล้วยืนยันครั้งเดียว มีผลกับข้อความใหม่และเอเจนต์ย่อยทุกแชทจนกว่าจะเลือกโหมดอื่น เว้นแต่[กฎของคุณ](#permission-rules)ห้ามหรือให้ถาม เอเจนต์สามารถแก้ไขหรือลบไฟล์นอกโปรเจกต์และส่งข้อมูลออกไปได้ตามสิทธิ์ของระบบ

Settings saved by an earlier version become one of the four modes. Full access that still asked about some steps returns to Auto until you confirm it anew. **Allow all commands and files** becomes Full access. Plan and Don’t ask become Manual. **Run without prompts** is gone.

For a trusted `pipe 2` host, the setting is `permissions.allowAllCommands: true` with `defaultMode` set to `auto` or `bypassPermissions`. It defaults to off, and `bypassPermissions` alone keeps the narrower checks for such a host. A disabled Full access mode, a required prompt policy or custom shell rules disable this option. Full access then follows those settings. Chat messages and tool arguments cannot grant it.

#### Standard permission checks

Click the shield beside **Build** in chat, even while a command is running, or open **Settings → Permissions**. The shield shows the active task’s permissions while work is running. When the saved setting differs, the menu and composer footer show both the current task and new messages. Narrow windows show just the shield. Choosing **Full access** opens a warning about files, terminal commands and network access. Only **Confirm** applies it. **Cancel** or Escape keeps the existing mode.

During an **Auto** task, choose **Full access** in that chat and confirm once. When the dialog says it applies to this task, every call can continue immediately, including calls waiting for the Auto classifier. The running task still respects mandatory rules. Choose Auto again in the same chat to revoke the grant for subsequent calls. A command already running is unaffected.

Waja saves the selection on this Mac for new messages in all chats after the running task acknowledges the change. Other running jobs, workers and pending approvals keep their original permissions. Each queued message keeps the mode selected when you sent it. For a pending question, a queued request, an older CLI or a change made in Settings, enabling Full access only affects new messages. A one-time or turn approval stays with the process where you gave it. If a background terminal or a timeout prevents a safe switch, Waja keeps the unsent message for retry. Wait for the terminal to finish or restart the chat process before retrying.

| Mode | Setting | What happens |
| --- | --- | --- |
| Auto (initial setting) | `auto` | Edits, project scripts, network access and files outside the project run without asking. Waja asks you before a command that deletes, needs privileges, publishes or may expose secrets. For a shell command that it cannot look into, it first asks the configured model in a separate, tool-free call, which consumes provider tokens. Only an explicit `ALLOW` runs the command. Otherwise you are asked. The same holds for text typed into a running program and for calls to connected servers and extension tools. |
| Manual | `default` or `manual` | Ask before most edits, shell commands, network access and any file outside the project. |
| Accept edits | `acceptEdits` | Also allow simple local `mkdir`, `touch`, file `cp` and `mv`, and literal single-quoted `echo` writes. Paths with links, hidden names or shell expansions need review, and so does any file outside the project. |
| Plan (hosts only) | `plan` | The host permits workspace readers and recognized read-only terminal commands in Build and Goal. A Plan message also excludes the terminal. |
| Don’t ask (hosts only) | `dontAsk` | Run known reads and pre-approved actions. Refuse calls that would prompt. |
| Full access | `bypassPermissions` | Confirm once. Every command and file access runs without asking, unless a [permission rule](#permission-rules) denies it or asks first. |

The desktop file `~/Library/Application Support/Waja/settings.json` contains `defaultMode` and a `permissions` object. Close Waja before editing the file. Set `permissions.disableAutoMode` or `permissions.disableBypassPermissionsMode` to `"disable"` to hide the corresponding option and fall back to Manual if selected. Set `permissions.denyInsteadOfPrompting` to `true` to refuse calls needing approval. The optional `additionalDirectories` list takes absolute directory paths. The lists `allow`, `ask` and `deny` take [permission rules](#permission-rules). Review what you allow carefully. `permissions.alwaysAsk` requests approval even for ordinary reads.

When Waja cannot read this file, because of one comma too many for example, it asks before every step. A list with rules that it cannot read denies instead. In both cases your file is kept as `settings-unread.json` in the same folder, and a note in the sidebar and in [**Settings → Permissions**](ui/shots/window-settings-unread-light.png) says so until you mend it and name it `settings.json` again, or delete it.

These checks apply to chat tool invocations. They cannot constrain a program once it starts, protect against every unexpected shell behavior, or replace macOS permissions. Waja Control retains its own screen-sharing and action confirmations.

#### Working without interruptions

For a long task, choose **Auto**. It stops only for the steps in [the table below](#commands-that-need-a-separate-decision). Set `permissions.denyInsteadOfPrompting` to refuse those steps as well. The agent can then finish independent work and report what remains. An unattended job cannot switch to Full access mid-run.

The file tools `read`, `write`, `edit`, `glob`, `grep` and `revert` reach files outside the project. Manual and Accept edits ask you for each such call. Auto asks only for files that may hold keys, the settings of the Waja app, `.git` and `.waja`, and places whose files start programs. Full access asks only when a [permission rule](#permission-rules) says so. In every other mode the file tools refuse Waja's own home folder. When a path leads somewhere else through a link, the card shows the real place. Plan and Don’t ask refuse files outside the project.

Auto and Full access recognize [local inspection commands](docs/command-catalog.md) across projects in any programming language. Waja checks the whole pipeline, arguments and paths. Project builds, tests and edits can run code and still go through the selected mode's checks. See [the Waja permission guide](docs/command-research.md) for examples and limits.

For finite commands that outlast the first wait, the agent can call `terminal` with only the same session number, for example `{"session":0}`. For a job of minutes it sets `wait_seconds`, from 1 to 540, with the command or with the session number. The call then stays until the job ends, asks a question or the time is up. The first long wait also comes back once after a minute if the job has printed something, so the agent can end one that goes wrong. Waja keeps the exit status even if the command finished silently between waits. A pending command still needs a result before the agent can report success.

In all modes, the agent handles routine, reversible choices within your request. It asks for a preference when you request a choice or a missing decision materially affects the result or safety. A reply to a question never grants tool permissions.

In **Auto**, Waja checks the whole shell call before running any part of it. When you deny a call, the agent receives the reason and can try a narrower, permitted method or finish independent work. Explicit ask rules can still require a decision. Questions about what you want and macOS system permissions remain separate.

The chat shows why an operation stopped or returned incomplete results. **Skipped** covers an unconfirmed or unsupported operation that never started. **Blocked** means the user or a permission rule prevented execution. **Partial** means a disk check returned usable measurements along with errors. **Failed** covers a disk check that errored without usable measurements, or another tool error. Expand a group to see each outcome and the tool response. Waja records outcomes separately from the conversation sent to the provider.

Auto and Full access run read-only disk checks through the terminal, including outside the project. With **Always ask** off and no custom shell rules, commands such as `df -h / ~` and `du -sh -- ~/* ~/.[!.]* 2>/dev/null | sort -hr | head -25` run without an approval card. For a read-only search try `find ~/Downloads -maxdepth 2 -type f -size +100M | head -20`. Use literal search roots and quote name patterns. Waja checks the entire request before running a separate `find` for each root. Grouped alternatives keep their `-prune` behavior and the combined results share a single pipeline limit. External searches omit common credential stores and do not follow links during traversal. For a name search piped to `xargs du -sh`, Waja passes the matching paths directly to `du` in batches, including names with spaces. Broad size listings retain protected totals and omit their paths. Actions such as `-exec`, `-delete` and writing results to a file do not qualify for this permission. Waja checks the complete sequence and runs supported commands in a clean subshell, so `cd ~` leaves the next command in its original folder. Terminal output can include filenames and paths sent to the model. For supported disk checks Waja counts access errors, missing paths and other diagnostics separately, even when the command suppresses standard error. The agent continues with the available measurements and notes any gaps. Inaccessible folders, snapshots and shared blocks can affect reported sizes. Review candidates before deleting anything.

For example, combining an environment dump with a folder listing can block both. The agent can check one exact uppercase variable name with `env_status` and list the directory separately. The tool reports only whether the value is nonempty in the Waja session. It does not list variables, read credential files or return values. It is available in Auto and Full access with Always ask off and no custom shell rules.

A presence check such as `printenv SERVICE_TOKEN` is redirected to `env_status` without exposing the value. Adding a deletion, file read, write redirect or script to a storage check makes the combined command ineligible for automatic disk inspection.

For a local site preview, Waja directs the agent to use a separate terminal session with `background=true`, bind the server to `127.0.0.1`, serve only the requested public subdirectory and verify the URL from another session. In Auto and Full access, an uninspectable detached launch with `nohup` or `&` is skipped as a whole and the agent gets instructions for the supported workflow. Always ask and shell rules still take precedence. A site outside the allowed folders requires separate access.

#### Approvals for one task

The [approval card](ui/shots/window-asks-dark.png) shows the active permission mode. **Allow once** covers just the displayed step. **Allow for this task** covers routine steps in the same agent until the turn ends, you stop it or a new request enters the conversation. The grant does not change the saved mode or extend to other agents.

Denying a prompt also refuses identical retries in that task, including simultaneous duplicates. A change of tool, arguments, working directory or review reason requires a fresh decision. The next task starts with a clean slate. **Allow once** never carries over to another call. **Always ask** and matching explicit ask rules still apply to each call.

For inline Python edits, Waja recognizes a standalone, quoted here-document run from the project root, optionally preceded by `cd` to that root. It checks literal filenames in `open()` calls and a small set of text operations. Auto runs each recognized edit and can also check a single quoted `python3 -c` text edit. Run verification in a separate call. Full access covers both forms of recognized local text edits, whether selected before sending or confirmed during an Auto task. In Manual and Accept edits, the first matching here-document requires a decision. Select **Allow for this task** on that card to include subsequent matching here-documents in the same task. Ordinary task approvals alone do not grant this access. Always ask, custom shell rules, ambiguous scripts and protected operations keep their separate checks. Only approve scripts you trust. Python runs with your account’s permissions.

Auto runs the built-in `memory` and `revert` tools directly. Saving or forgetting project and global notes and restoring a snapshot require no approval or model permission check. Waja still checks the workspace and refuses to overwrite later file changes. **Always ask** takes precedence. Manual requests one-time approval for changes. Plan and Don’t ask refuse changes.

#### Commands that need a separate decision

The desktop checks every visible shell subcommand, including pipelines and `&&` lists, before the read shortcut, Auto classifier, saved permissions or a grant for the rest of the turn. The permission card shows why a command needs review. Interactive approvals for protected calls cover one call only. Auto asks you about them, except for a path outside the working folder, which it allows, and a shell command to review, which the model judges first. Plan and Don’t ask refuse them, as does `denyInsteadOfPrompting`. Full access runs them all, unless a [permission rule](#permission-rules) denies one or asks first.

| Reason | Examples |
|---|---|
| Secrets | Environment keys, `.env`, SSH keys, `.npmrc`, `.pypirc`, cloud and container credentials |
| Data loss and system changes | `rm`, `find -delete`, `dd`, `diskutil`, `sudo`, `chmod`, `chown`, stopping processes and changing system services |
| Waja itself | Every `waja` command except `waja query …` and `waja keeper status`, also behind `sh -c`, `xargs` and the like, and every command that names a path in Waja's own home folder. A command built from a variable, a command substitution or a pipe into a shell is not seen, like for `rm`. A worker's copy of the project lies there too and counts as a working folder. |
| Files that start programs | Shell profiles, `LaunchAgents`, `LaunchDaemons`, `~/.config/autostart`, `~/.config/systemd` and the settings of the Waja app |
| Repository and distribution | Access to `.git` or `.waja`, Git push, reset, clean, checkout, rebase, branch deletion, package publishing and container pruning |
| Working folder boundary | External paths, including a new file under a symlink to another folder. Use `additionalDirectories` for other trusted roots. |
| Shell review | Dynamic execution such as `eval`, shell scripts via `sh -c`, command substitutions, ambiguous redirects or an explicit ask rule |

The [scanner](crates/ext/src/gate/shell.rs) checks visible command names and path arguments. It cannot predict what an executable, alias, glob or script will do.

#### Permission rules

Write down what Waja must never do, what it has to ask you about and what it may do without a question. Rules are written as in [Claude Code](https://code.claude.com/docs/en/permissions). They hold in the app, in a terminal session, for every worker and for agents that work with Claude Code. Your own go into `~/.waja/config.json`:

```json
{
  "permissions": {
    "deny": ["Read(.env)", "Bash(npm publish *)"],
    "ask": ["Bash(git push *)", "WebFetch"],
    "allow": ["Bash(npm run *)", "Edit(src/**)"]
  }
}
```

> **When you update to this version:** the `deny` and `ask` rules that you have in `~/.claude/settings.json` for Claude Code hold in Waja from now on. In a terminal session nobody can be asked, so an `ask` is a refusal there. To leave the files of Claude Code out, set `"claudeFiles": false` in `permissions` of `~/.waja/config.json`.

A `deny` from any file wins over everything, then `ask`, then `allow`, however narrow each one is.

- **`deny`**: nothing runs, in every mode, Full access included. The agent is told which rule in which file it was, and not to try another way.
- **`ask`**: you are asked for each call, also in Auto and Full access. [The card](ui/shots/window-ask-rule-light.png) names the rule and its file, and has no button for the whole task. Where nobody can answer (a terminal session, Don’t ask, `denyInsteadOfPrompting`) the call is refused.
- **`allow`**: answers for ordinary changes and for files outside the project. Secrets, deletions, the files of Waja itself, commands that Waja cannot look into, Plan, Always ask and a tool of an app that is set to ask first go on as without the rule. Each part of `a && b` needs a rule of its own.

| Rule | What it is about |
|---|---|
| `Bash`, `Bash(npm run *)` | Commands, and text typed into a running program. `*` stands for any text. A space and `*` at the end match the command without arguments too. |
| `Read(path)` | Reading and searching a file, also by a command that names it |
| `Edit(path)` | Changing a file, also by a command that writes to it. `Edit` alone in `ask` and `deny` is about every command that is known to write. |
| `Write(path)`, `Glob(path)`, `Grep(path)` | As `Edit(path)` and `Read(path)`, in `ask` and `deny` only |
| `WebFetch`, `WebFetch(domain:example.com)`, `WebSearch` | Opening an address, also in the browser, and searching the web |
| `mcp__notion`, `mcp__notion__search` | The tools of an app or an MCP server, or one of them |
| `Skill(name)`, `Agent(name)` | Using a skill, and handing work to an agent |
| `*`, `mcp__*` | Everything, and every app, in `ask` and `deny` only |

Paths are patterns as in `.gitignore`: `//etc/hosts` counts from the root of the disk, `~/notes/**` from your home folder, `src/**` from the working folder, and `/docs/**` from where the rule stands, which is `~/.claude` for `~/.claude/settings.json` and else the working folder. A name alone, such as `.env`, matches in every folder.

Waja reads these files anew for each message:

| File | What counts |
|---|---|
| `~/.waja/config.json` | `deny`, `ask`, `allow` |
| `.waja/config.json` of a project | `deny` and `ask`. `allow` once you trust the project |
| `~/.claude/settings.json`, and `.claude/settings.json` and `.claude/settings.local.json` of the project | `deny` and `ask` |
| `managed-settings.json` of your organization for Claude Code | `deny` and `ask` |

- Of the files of Claude Code only `permissions` is read. What you allowed there, you allowed Claude Code and not the model that Waja uses, so `allow` does not count.
- [**Settings → Permissions**](ui/shots/window-settings-rules-light.png) (สิทธิ์การทำงาน) shows the rules in the settings of the app and every file with its rules. `waja query permissions` prints those of the files as JSON.
- A rule that Waja does not understand is skipped and shown there with the reason. A terminal session tells of it when it starts.
- When [a file cannot be read](ui/shots/window-settings-rules-broken-light.png), nobody knows what it forbids. Every call is asked for until you mend it, and refused in a terminal session. With a mistake in the JSON of `~/.waja/config.json` itself Waja does not start, and names the line.
- Rules cannot be given with `--config`. Waja refuses to start with them.
- As soon as there is one `deny` or `ask`, changing one of these files is asked for in every mode, or an agent could take its own limits away.

**A rule sees the text of a command, not what a program does.** It does not see a name that is put together from variables, a file that a script opens by itself, or what `grep -r` finds from a folder above. `Bash(git push --force *)` does not match `git push origin main --force`, so deny or ask about `Bash(git push *)`. Rules are no sandbox. Claude Code has the same limits.

If order is to decide, use `rules`. There the last rule that matches wins within the file, and the result then counts as a `deny`, `ask` or `allow` of that file:

```json
{
  "permissions": {
    "rules": [
      { "action": "shell", "resource": "git *", "effect": "ask" },
      { "action": "shell", "resource": "git status *", "effect": "allow" },
      { "action": "shell", "resource": "git push *", "effect": "deny" }
    ]
  }
}
```

The `action` is `shell`, `read`, `edit`, `webfetch`, `websearch`, `skill`, `subagent`, `<server>_<tool>` or a pattern such as `*`. In `resource`, `*` stands for any text and `?` for one character.

The settings file of the desktop app takes the same lists. Its `rules` for `shell` are stricter: with a `deny` among them Waja blocks every command whose syntax it cannot check, a list that is wrong denies everything, and Full access keeps its narrower checks. A new `deny` or `ask` there also holds for chats that went on while the app was closed.

### English and Thai dictation

Click the microphone icon in the composer and allow the microphone when prompted. A live transcript appears beside the waveform and can change as you speak. Press Esc or click × to cancel, or use the arrow to finish early. Waja listens to the input chosen in the system’s sound settings. If that microphone gives no sound at all for two seconds, as a muted Bluetooth headset does, Waja goes on with the Mac’s own microphone, including what it heard meanwhile, and says so. Sounds without words do not end the recording. After an update macOS may ask for the microphone again: allow it first, then speak. The default Lomasub-open model (299 MB) detects English and Thai per speech segment. Try switching languages in the same message. Use **Settings → Shortcuts → Voice input** to download it, choose a shortcut, set the silence delay or add word hints. Tap Option+Space for automatic silence detection, or hold it while speaking. The final transcript sends automatically. If the chat changes or cannot receive the message, Waja keeps the transcript for review. Speech cannot approve commands. The optional Thai reply voice starts off.

Recordings stay in memory in the helper. The chat receives the transcript and matching word hints. Any text or attachments in the composer stay in your draft. The app keeps models under `~/Library/Application Support/Waja/Models` and voice preferences, the dictionary and aggregate correction counts in `voice.json` beside that directory.

The bundle script verifies the native sherpa-onnx archive. For direct Cargo builds and offline UI tests on Apple silicon, prepare that archive first and set `export SHERPA_ONNX_LIB_DIR="$(ui/scripts/speech-native.sh)"` from the repository root. Cache dependencies with `(cd ui && cargo fetch --locked)` before going offline.

## Browser demo

The demo plays a sample conversation locally. It cannot run commands or connect to a provider. Use `wasm-bindgen-cli` 0.2.129 to match the UI lockfile. Run Cargo from `ui/` so it picks up the WebAssembly stack setting.

```bash
cd ui
CARGO_PROFILE_DEV_DEBUG=0 cargo build --locked -p waja-web --target wasm32-unknown-unknown
wasm-bindgen --target web --out-dir target/web --out-name app target/wasm32-unknown-unknown/debug/waja_web.wasm
cp apps/web/index.html apps/desktop/icons/Waja.svg target/web/
python3 -m http.server 8080 --bind 127.0.0.1 --directory target/web
```

Open [the local demo](http://127.0.0.1:8080/) in a browser. The debug build is large and intended for local testing.

## Set up a provider

Waja keeps its settings and chats in `~/.waja`. Set `WAJA_HOME` to use another folder. Your own `config.json`, `.env`, `AGENTS.md`, `skills/`, `prompts/`, `plugins/`, `commands/` and `references/` are directly in it.

Earlier versions had these in `~/.waja/config/.waja/`. The first start of this version moves them and leaves a link there, so that an earlier version goes on with the same files. The files that were in use go on being used. If `~/.waja` had a file or folder of the same name, which no version read until now, it is laid aside in `~/.waja/config/.waja-before/`, and `waja` names it at each start in the terminal until you remove it. When you had made `~/.waja/config/.waja` a link to a folder elsewhere, nothing moves and that folder stays in use. The same holds when it is a repository (`.git`), which would otherwise take in the keys and chats in `~/.waja`.

### LiteLLM (the first choice)

Point Waja at your own LiteLLM proxy and pick a model:

```bash
waja provider litellm <url-of-your-proxy>
waja models
waja model <id>
```

`waja models` lists what the proxy offers. Give the key in one of two ways:

- the environment variable `LITELLM_API_KEY`, or
- a line `LITELLM_API_KEY=...` in the file `.env` of the Waja home (`~/.waja/.env`). A variable that is already set in the environment is not replaced by the file.

Set the key yourself, in your own terminal or editor. Do not put it on a command line, in a config file under version control, or in a chat.

### Other providers

`waja provider` shows the current provider. `waja provider <name>` selects one of the presets that ship with Waja. The key of a provider is read from `<NAME>_API_KEY` (upper case, every character that is not a letter, a digit or `_` becomes `_`).

- `anthropic` (`ANTHROPIC_API_KEY`) and `gemini` (`GEMINI_API_KEY`): written from the official documentation and tested offline against it. Not yet run against the live API.
- Chat-completions providers: `openrouter`, `venice`, `openai`, `groq`, `deepseek`, `mistral`, `xai`, `together`, `fireworks`, `cerebras`, `nvidia`, `huggingface`, `moonshot`, `alibaba`, `zai`, `minimax`, `deepinfra`, `sambanova`, `vercel`, `waja-zen`, `waja-go`. They ship as presets and have never been run against their live APIs.
- `chatgpt`: the models of your ChatGPT plan. It takes a sign-in in the browser instead of a key, see below.
- Local servers: `ollama`, `lmstudio`, `llamacpp`, `vllm`. Give the address with `waja provider <name> <url>`.
- `custom`: any chat-completions endpoint. Give the address with `waja provider custom <url>`.

### Your ChatGPT plan

Choose **ChatGPT** as the provider in the app, then press [**Sign in with ChatGPT**](ui/shots/window-setup-sign-in-light.png) (ล็อกอินด้วย ChatGPT). Without the app:

```bash
waja account connect chatgpt      # prints the address to sign in at, and waits up to 15 minutes
waja provider chatgpt
waja models
```

Waja signs in under its own name through the sign-in that OpenAI offers to other programs. It does not read the files of the Codex CLI. What it uses counts against the limits of your plan. The tokens are kept in `model-auth/chatgpt.json` in the Waja home, readable by your user only, and go to OpenAI alone. **Sign out** (ออกจากระบบ) or `waja account disconnect chatgpt` deletes them. You can also withdraw the permission in the settings of ChatGPT.

OpenAI does not document that the list of models tells how much each can take in. Waja uses the number if it is there. If it is not, Waja counts on 32,768 tokens and sums up long chats early, so set `context_window` in the config to what your model takes.

### Agents that work with Claude Code

An agent of a team can do its work with the [Claude Code](https://code.claude.com/docs/en/overview) that you have installed and signed in to, on your Claude plan. This is off until you switch it on.

> The documents of Anthropic do not clearly say that another app may drive Claude Code like this. Read [the terms](https://code.claude.com/docs/en/legal-and-compliance) before you switch it on. What it uses counts against the limits of your plan.

1. Install it with `npm install -g @anthropic-ai/claude-code` and sign in with `claude auth login`. Waja does not sign in for you. Of its files it reads only the [permission rules](#permission-rules) in the settings, unless you switch that off.
2. Switch on [**Let agents work with Claude Code**](ui/shots/window-settings-plans-claude-off-light.png) (ให้เอเจนต์ทำงานด้วย Claude Code) in **Settings → Providers**, or run `waja claude on`. `waja claude off` takes it back.
3. In the form of an agent choose [**Works with**](ui/shots/window-agent-claude-light.png) (ทำงานด้วย) → **Claude Code**. In `agent.json` that is `"runs": "claude"`.

A team leader then hands work to this agent as to any other, for instance with `@team sequential Ada`. A chat with the agent itself still uses the model of Waja.

- Waja starts the unmodified program `claude` without your settings, hooks and plugins, and with its tools for files, searches and commands only. An agent that may only read gets no tool that writes or runs commands. Skills and apps of Waja are not there. The `deny` and `ask` rules in your settings of Claude Code hold all the same, because Waja judges each call by them.
- Before Claude Code uses a tool it asks Waja, and Waja decides by the mode of the chat as for its own tools: the same questions, the same refusals. In a session in the terminal Waja asks nothing, and so nothing is asked there either. What your [permission rules](#permission-rules) deny or ask about is refused.
- None of the keys in the environment go to it, `ANTHROPIC_API_KEY` included, so the work never turns to paid use of the API by that. Waja also looks at `claude auth status` first: when Claude Code is signed in to the API and not to a plan, it does no work.
- When Claude Code uses a tool that Waja was not asked about, Waja stops the work and tells the leader. That can happen where an organization manages the settings of Claude Code. The first such step has run by then.
- It hands no work on, and no other model steps in when it fails or when the limit of the plan is reached. The leader is told why.

### What is left of your plans

**Settings → Providers → Plans and quota** (แผนและโควต้า) shows [how much of each plan is left](ui/shots/window-settings-plans-light.png) and when it is reset. The numbers are read when you open the page or press **Refresh** (อ่านใหม่), and the page says how old they are.

- **ChatGPT**: read through the [Codex CLI](https://github.com/openai/codex), because OpenAI offers other programs no way to ask. Install it and run `codex login` with the same account. The numbers are those of the account that the Codex CLI is signed in with, even if Waja is signed in with another one.
- **OpenCode Go**: read from OpenCode with the key of the provider `waja-go`.
- **OpenCode Zen**: OpenCode does not tell what is left.
- **Claude Code**: it tells [its limits](ui/shots/window-settings-plans-claude-light.png) only while it works, so the numbers are those of the last work of an agent. They are kept in `claude-code-quota.json` in the Waja home.

`waja query quota` prints the same as JSON.

## Use

```bash
waja                          # a session in the terminal
waja resume                   # list saved chats
waja resume <id>              # go on with a saved chat, in a session
waja trust                    # trust the project folders found from here upward
```

`waja` with no arguments starts a session. On a terminal (input and output both) Waja shows a prompt, creates a chat, saves it, and redraws a saved chat when you resume it. With piped input there is no prompt: Waja reads one message per line and answers each one, and it does not create or save a chat unless you pass `--isolated`. A piped `waja resume <id>` goes on with that saved chat and saves to it: the lines you send and the conversation are added to it, but what Waja writes back is not added to its scrollback. You type one line at a time. Commands start with `/` in a session: `/help` lists them, `/exit` leaves, `/new` starts a new chat, `/stop` or Ctrl+C interrupts the answer that is being made, `/cwd`, `/model`, `/provider`, `/models`, `/terminals`, `/cleanup <days>`.

A project folder is a folder, from the working folder upward, that holds an `AGENTS.md`, a `.waja` folder or `.agents/skills`. Two do not count: the `.waja` that is Waja's own home, and `.agents/skills` in your own home folder. What a project folder brings is used only when you trust it. At every start, until you decide, Waja says on one line which project folders you have not decided on, and skips them. `waja trust` trusts every project folder from the working folder upward; `waja trust off` takes that back, and then they are skipped without a word.

For a program that drives Waja, `waja --isolated pipe` reads from piped input and talks in JSON lines: one turn, which the program can steer and stop. It refuses to run without `--isolated`, or when input is a terminal. A front end that shows many turns of one chat uses `pipe 2`, see "For a front end". `--isolated` keeps the overrides, settings and secrets in the chat. `--config='{"model":"..."}'` overrides settings for one process.

## For a front end

A program that shows Waja to a person (an app, a web page) starts it as a child process and talks to it in JSON lines, one message per line, over stdin and stdout. This is protocol version 2.

A message may include a positive integer `context_window` for the selected model and a whole percentage `compact_at` from 1 to 100. This overrides the core `compact_at` setting for that request. On an idle chat, send `{"compact":{}}` with optional inference settings and `context_window` to start a separate `turn` with `why` set to `compact`. It adds no user message or assistant reply.

During a turn, `{"compaction":{"state":"running"}}` starts a transient chat status. Replace it on `completed` and clear it on `unchanged`, `failed`, interruption or error. A saved transcript includes `{"compacted":{}}` for automatic summaries. A manual summary includes `manual: true` and any usage samples on its own marker. Summary contents stay out of the event stream. Count `usage.waja.kind = "compaction"` in session totals and keep it separate from the lead input gauge.

A tool that a script calls in Code Mode is a `step` of its own. When it begins, `parent` is the `id` of the step of the script, so a front end can show the calls in place of the script. A saved transcript has them in `calls` of the `step` of the script, in the order in which they began. Chats from before this have none.

A saved transcript has a `team` item for each team, behind the step that sent it out. Its `members` have the `id`, `parent`, `depth`, `role`, `task`, `state` and `output` of each worker. `began`, `took` and the `at` of the phases in `did` are in seconds. They are missing for a team from before Waja kept them. A worker `id` is unique in its turn only.

`again: true` marks a call that is the same as the one that the script made just before it, as in a loop. A front end can show those as one line with a count. What a script looks for with `search()` is told as a step too: `search_tools` with the words, or `load_tools` with the server whose tools it takes in. The requests to that server have this step as their `parent`.

The optional `usage.waja` object describes one model stream. Worker IDs and parent IDs refer to supervisor steps within the turn. A saved answer carries these records in `assistant.samples` alongside `worked_ms`. The measurements contain no prompt text, tool arguments or results. `usage.context` lists what the request held by category, each with an estimate of its tokens and the largest pieces in it. Their short names may be a command or a file path, so this list is not kept in the transcript: `query chat` counts it again from the saved chat. Clients can use the optional `windows` map next to `models` in the models query to resolve a context limit.

A saved `thought` tells in `took` how many seconds the model thought. The time is kept beside the messages, so the model never gets it. Chats from before this have none.

```bash
waja --isolated pipe 2 approve=changes          # a new chat
waja --isolated resume <id> pipe 2 approve=changes   # go on with a saved chat
```

`--isolated` is required. The desktop sends `approve=auto` by default, or one of the [chat permission modes](#chat-permissions). A trusted host can supply a final `permissions=<JSON>` argument with the settings instead. For legacy clients, `approve=changes` asks before everything that is not a known read, `approve=all` asks before every call, except one that only waits for a running command or resets a shell, and without it nothing is asked. The first line Waja writes is always `session`, with the id of the chat, `protocol: 2` and the `features` it has (today `approve`, `queue` and `turn_access`). Then the front end can send:

```json
{"message":{"id":1,"text":"list the files here"}}
```

With the `turn_access` feature a trusted client can send `{"turn_access":{"id":10,"generation":1,"enabled":true}}` after explicit user confirmation during an Auto task. Count every `turn` and `read` since `session` starting from zero. Use the count captured when showing the dialog and wait for the matching `reply` with code 0 before applying the selection. Send `enabled:false` with a fresh id and the same generation to revoke. Stale requests are rejected. A grant ends with the task and cannot answer a question.

Waja answers with lines such as these while it works (`turn`, `delta`, `step`, `ask`, `usage`, `assistant`, `waiting`, and at the end `done` or `error`):

```json
{"turn":{"why":"message"}}
{"ask":{"id":7,"step":4,"tool":"terminal","args":{"command":"rm -rf build"},"cwd":"/work/app","reason":"change"}}
```

A question is answered with `{"answer":{"id":7,"allow":"once"}}` (`once`, `turn` or `no`). `cwd` is the folder in which the command would run now: the one the shell of that session is in, also after an earlier `cd`, or the one a new session starts in. Where another program is in front in the session, such as a shell inside the shell or one that waits for an `input`, it is the folder of that program. The system tells it, not the output of the shell, so nothing a command prints can change it; it is empty when the folder is not known, as for a program that runs as another user. Where it has changed between the question and an `once`, nothing is run or typed and the model is told to call again. A `cd` inside the command itself is not followed: read the command. `ssh`, a container and the like run somewhere that this folder says nothing about. The other messages to Waja are `continue` and `command` (the commands of a session, but not those that start a new program: `cwd`, `reload`, `resume`, `clear`).

Rules a front end has to know:

- **Closing stdin stops everything.** Every open question counts as not allowed, the turn is interrupted and the process ends with code 0. The shells of the chat, and in each the program that runs in front, are told to hang up at the same time, and what is still there one second later is killed. So the process ends at once when they do as they are told (0.02 seconds after the closing, with one shell or two, also right after a `stop`) and after little more than one second when they do not (1.02 to 1.17 seconds, with one shell or four; all measured on one machine). Then these shells and programs are gone and the chat can be opened again. What a command put in the background or detached (`nohup x &`, `setsid`) is at most told to hang up, by its shell, and may go on running: Waja neither waits for it nor kills it.
- **Messages while Waja works.** A message sent during a turn is `queued` and joins the turn at its next step; the model then gets it and Waja says `read`. A message that was `queued` before a `turn` with `why: queue` and was not `read` by the end of that turn was dropped and has to be sent again. After any other turn, unread messages still wait. A turn of the queue that cannot start at all is told as that `turn` followed by an `error` with the text, not as `bad`.
- **`stop` ends the whole command that runs**, not only the program in front: the commands behind it do not run, and the shell keeps its folder and its variables. A script with a `trap` of its own for the interrupt may go on, and so may one that runs as a program (`sh deploy.sh`) when the program in it handles the interrupt itself.
- A line that cannot be used gets `bad` with the reason, and the process goes on. Where the line was a `message`, an `answer` or a `command` with an `id` that could be read, `bad` has that `id`: `{"bad":{"id":12,"text":"The message is empty"}}`.
- **Nothing follows a step that is `open`.** The tool returned, and its program goes on in the background or waits for an input. Whether programs still run is asked with `{"command":{"id":4,"line":"terminals"}}`: the output of the `reply` is a table of them, or `No running terminals` and a line feed when there are none.
- **A chat that is open keeps the provider, the model and the key it was started with.** After `key set`, or a change of the provider or the model, close it and open it again with `resume`: from then on it uses the new ones.
- **When the provider cannot be reached or is overloaded**, Waja goes on trying, at once and then about every minute, later more seldom, until the provider answers or the turn is stopped with `{"command":{"id":2,"line":"stop"}}`. The front end gets `{"waiting":{"text":"..."}}` with the reason after the second failure in a row, or when a reply broke off. It is not repeated at every try. The next `delta`, `assistant`, `usage`, `step`, `done` or `error` means that the waiting is over. A `delta` that came before `waiting` with no `usage` behind it belongs to a reply that broke off: it is void, with the `assistant` that repeats it, and the reply comes again from its start.
- The text of an error does not repeat the key of the provider: where the provider's answer holds the key, or the value of a header that was sent to it, there stands `[hidden]`. What is shorter than 8 characters is not looked for. The address of the provider is told as `query setup` shows it: without a user, a password or a query.
- **When Waja itself breaks off in a turn** (a bug in it, told on stderr), that turn ends with `error` and the process ends with code 1. The chat is free then: open it again with `resume` and send `continue`.
- A reader skips fields and kinds that it does not know. In version 2 the messages only get additions.
- Only protocol lines go to stdout. Warnings (for instance that a project folder is not trusted yet) and the text of a failure go to stderr. When the program cannot start at all, stdout is empty, stderr has one line that begins with `Error: ` and the exit code is 1.

Short commands run once and print one line of JSON on stdout (they are not part of a chat, and each needs its own process):

```bash
waja query chats | chat <id> [until=<at>] | context <id> [<place>] | models | providers | quota | permissions | setup | folder
waja query agents | agent <id> | skills | skill <name> | schedules | apps | app <id> | library
waja query rooms | room <id> [before=<line>]          # the rooms with their threads, and the last lines of one board
echo "New name" | waja chat rename <id>
waja chat delete <id>
echo '{"add":{"when":"daily 09:00","text":"..."}}' | waja chat schedule <id>    # or {"remove":{...}} with the same fields
echo '{"cwd":"/work/app","when":"every 2h","text":"..."}' | waja agent schedule <id>   # in a new chat of the agent
echo '{"name":"Sales","folder":"/work/sales","agents":["analyst","lead"],"lead":"lead"}' | waja room save [<id>]
waja room delete <id>                                 # with the chats of its agents; the files in its folder stay
echo '{"value":"Amounts are in thousands"}' | waja room note <id>          # read by its agents once "memory" is on
echo '{"value":"...","waiting":true}' | waja room keep | forget <id> <key> # a note as it was read; one that has changed since stays
echo '{"add":{"when":"daily 09:00","text":"...","to":["analyst"]}}' | waja room schedule <id>   # or {"remove":{...}}
echo '{}' | waja app connect <id>                      # {"url":"https://...","title":"..."} without an id
printf '{"key":"%s"}\n' "$KEY" | waja app connect <id>  # for one with a key, which comes on stdin, never as an argument
echo '{"tools":{"find":"allow"},"other":"ask"}' | waja app set <id>      # allow | ask | off
waja app refresh | disconnect <id>
waja claude on | off                                  # whether agents may work with Claude Code
echo '{"source":"https://github.com/..."}' | waja library check          # looks at a skill or an agent, and adds nothing
echo '{"hash":"..."}' | waja library add <number>      # what was looked at, within an hour
waja library news | remove <id>
echo '{"title":"...","says":"...","text":"..."}' | waja skill save [<name>]    # and: waja skill delete <name>
waja keeper status | stop                             # what goes on without the app
printf '%s\n' "$KEY" | waja key set <provider>      # the key comes on stdin, never as an argument
waja account connect | disconnect <provider>         # for a provider with `sign_in`; the first prints {"visit":{"url":"..."}} and waits
waja trust only <folder>                              # and: waja trust off only <folder>; for a project folder (one with AGENTS.md, .waja or .agents/skills) at or above the folder it is run in
```

`query setup` says whether a message can be sent (`ready`) without showing a key. `query context <id>` lists the pieces of the last request of a chat in the order in which they were sent, each with its category and an estimate of its tokens; with the place of a piece it tells its text. A saved chat keeps what that needs in `context.json`: the system prompt and the tools as they were sent, and the messages by their places in `messages.jsonl`. `chat rename`, `chat delete`, `key set` and `trust only` answer `{"ok":{}}`. A failure is one line on stderr that begins with `Error: ` and the exit code 1. A trusted folder's `AGENTS.md` and prompts count from the next message of a chat that is open; its skills, settings and plugins count from the next program.

The messages are defined in `protocol/waja.schema.json` (JSON Schema 2020-12), with examples, one per line, in `protocol/examples/` (`from_waja.jsonl`, `to_waja.jsonl`, `query.jsonl`). The lines of `from_waja.jsonl` show two sessions in the form and the order in which this program sends them, the first with `approve=changes` and the second with `approve=all`. A worker question uses `member` to identify the parent delegation step. The Rust types are in `crates/protocol`, which also builds for `wasm32-unknown-unknown`.

## What the model can reach

- The commands of the model run in a real shell, as you. There is no sandbox. In a terminal session, and in `pipe` without a number, Waja does not ask before a command runs. What your [permission rules](#permission-rules) deny or ask about is refused.
- With `pipe 2 approve=...` the front end asks you before a command runs. That is a question of the screen, not a sandbox: it is not part of the chat, so the same chat opened in a terminal does not ask. The terminal does not ask at all, and refuses what a permission rule asks about.
- That shell has the environment Waja was started with, and the values of the `.env` files Waja read. The keys of your providers are among them, so the model can read them.
- What a command prints goes into the conversation, which is sent to the provider with the next request, and into the saved chat when there is one.
- A project folder you trust can change the settings, among them the address that the key of a provider is sent to. Trust only folders whose `.waja` you have read.
- A relative `WAJA_HOME` is taken from the working folder, so the home, with its trust, settings and `.env`, would come from the folder you work in. Give an absolute one.

### Known limits of `approve`

This section describes the legacy CLI options. For desktop behavior see [Chat permissions](#chat-permissions).

With `approve=changes` a command runs at once when it is made only of known reads, alone or joined by `|`, `&&`, `||`, `;` or line breaks: commands such as `ls`, `cat`, `grep`, `find`, `sort`, `sed -n 3,20p`, `git status` and `cd`, each only with the options that are listed for it in `crates/ext/src/gate.rs`. Everything else is asked for, and so is every command that is seen to touch a secret.

What was allowed can do everything you can:

- A script or a program that was allowed runs with your rights and can do all that you can do. `find -exec`, `set`, `export -p`, `rgrep`, `rg -t` and reading `~/.zshrc` and the like are ordinary commands to the gate, not recognised reads of secrets. A permission "until the end of this work" (`turn`) covers them. It covers no secret, no `waja` command but `waja query …` and `waja keeper status`, and no command that names a path in Waja's own home folder.

The gate reads the text of a command, and of the disk only where the shell of the session is, where a `cd` in the command and the paths that it names lead, links included, and the names of the files below a folder that `grep -r` goes through. It looks into no file. It does not follow:

- a link that a pattern of the shell (`cat */a.txt`), `rg` or a program comes upon;
- aliases and variables, so a name that the shell puts together may still reach a secret;
- `xargs`, brace lists and `eval`, or some unusual quoting (quotes and backslashes in a name are taken off before it is judged).

Reads that run without a question can still start programs or show more than you expect:

- Some `git` reads run programs that the repository names. In a try with a scratch repository, `git status` ran `core.fsmonitor`, the `filter.*.clean` of a changed file and the `post-index-change` hook; `git diff --name-only` ran the clean filter; `git log` ran `gpg.program` for a signed commit when `log.showSignature` was set. `git show <revision>:<path>` ran nothing. `git status`, `git log` and `git ls-files` also ran the pager that the repository names (`core.pager`, `pager.<command>`) when their output went to a terminal, as it does in Waja. A repository that you did not write can therefore run a program on a read. That is why these run without a question only in the folder of the chat and below it.
- `grep -r` in a named folder (`grep -rn foo src`) runs without a question when no name below it tells of a secret and no hidden file lies there (`.gitignore` and its like aside), among at most 5,000 names. A key in a file with an ordinary name is not seen.
- A pattern with an extension (`cat *.csv`, `head data/*.txt`) prints every file that has it, also one named `credentials.csv`. `*.json`, and a pattern without an extension (`cat *`), are asked for.
- `diff` of two folders shows the files in them. It is asked for unless one of the two looks like a file with an extension, which a folder such as `conf.d` does too.
- `rg -g` with a plain word (`rg -g foo x`) runs without a question; with a glob it is asked for, unless the glob leaves files out (`!*.min.js`), and a glob such as `.e*` that could match `.env` is not seen as a secret, though `.env*` is.
- `rg` shows hidden files that `.gitignore`, `.ignore` or `.rgignore` take back in.

## Limits of P1

- Input is plain line reading. The text of the model and its tool calls are shown as plain text: no input box, no markdown, no status line. A pasted text of several lines becomes one message per line.
- You choose the provider and model with `provider` and `model`, and see model names with `models`. There is no dialog to choose from yet. `--config` holds for that process only and does not follow into `/new` or `/resume`.
- A project folder you have not trusted is skipped; Waja names the folders you have not decided on at every start until you decide, and one you refused with `waja trust off` is skipped silently. You trust folders with the `trust` command (every project folder from the working folder upward); nothing asks you.
- In a terminal session you cannot send a message while the model works. Interrupt with Ctrl+C or `/stop`. A front end can, see "For a front end".
- `/cleanup` deletes old chats without asking, and `resume` without an id only lists them.
- If the model answers with nothing, the turn ends quietly.
- The `body` setting of a model is not used yet.
- You cannot set the reasoning level. The default of the model is used.
- External plugins do not run yet, and there is no socket for `--session=`.

## Contributors

### Core Developers

| [<img src="https://avatars.githubusercontent.com/u/11708283?s=128" width="64" height="64" alt="MCode-Team">](https://github.com/MCode-Team) | [<img src="https://avatars.githubusercontent.com/u/23166477?s=128" width="64" height="64" alt="bunjamat">](https://github.com/bunjamat) |
| :---: | :---: |
| [@MCode-Team](https://github.com/MCode-Team) | [@bunjamat](https://github.com/bunjamat) |

### Community Contributors

| [<img src="https://avatars.githubusercontent.com/u/60727227?s=128" width="64" height="64" alt="xPocKDenGx">](https://github.com/xPocKDenGx) |
| :---: |
| [@xPocKDenGx](https://github.com/xPocKDenGx) |

<!-- Add Founder, UI/UX Designers and Testers as members are credited. Use GitHub avatar IDs and profile links, and keep email addresses private. -->

[View commit contributors on GitHub](https://github.com/waja-agent/waja/graphs/contributors)

## Origin and licence

Waja is a port of a0lite, which is MIT licensed and copyright Agent Zero, s.r.o. Waja is its own product and is not Agent Zero. It is under the MIT licence; `LICENSE` keeps the copyright line of Agent Zero, s.r.o. The working copies of teams are ported from [Open Vetta](https://github.com/openvetta/open-vetta) and stay under Apache-2.0, see `licenses/open-vetta-Apache-2.0.txt`.
