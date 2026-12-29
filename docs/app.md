# The Mac app

Installing, the workspace, the settings and voice. [Back to the README](../README.md)

Download the macOS arm64 DMG and its SHA256SUMS file from [GitHub Releases](https://github.com/waja-agent/waja/releases/latest). Verify the download with `shasum -a 256 -c SHA256SUMS` in the download folder. Open the image and drag Waja into Applications. The v0.2.8 build is ad hoc signed and has no Apple notarization. macOS may prevent it from opening.

Click the version at the bottom of the sidebar or in **Settings** to open **About Waja**. The Mac app checks public GitHub Releases at launch and every 12 hours. You can also choose **Check for Updates** or read **What’s New**.

In builds with the updater, **Update** downloads the newer stable Apple silicon release, verifies its SHA-256 against GitHub’s asset metadata, checks the app identity, version and code signature, then installs it in place and reopens Waja. Keep Waja in a writable folder. Finish active tasks and send or clear drafts first. The updater waits for a clean shutdown and keeps a backup until the new app launches. If launch fails immediately it attempts to restore and reopen the previous version. Ad hoc builds rely on the GitHub repository and release credentials for authenticity. Team-signed installations also require the same Apple signing team.

For an offline installation and rollback test on macOS, run `ui/scripts/update-test.sh`.

Build on Apple silicon with macOS 15 or later. The app includes `waja`, `waja-update`, `waja-speech` and Waja Control. Run the script from the repository root with the app closed.

```bash
ui/scripts/bundle.sh
open ui/target/Waja.app
```

Build the app icons with Xcode 26 or later. The screens, menu bar and [Icon Composer project](../ui/icons/icon.icon) share [Mark.svg](../ui/icons/icon.icon/Assets/Mark.svg). macOS selects the icon appearance for Waja and Waja Control. The bundle includes a static ICNS for older systems. Set `WAJA_ICON_BACKGROUND=transparent` when running `ui/scripts/bundle.sh` or `ui/scripts/dmg.sh` to give that fallback a transparent background.

After editing the mark, run `ui/scripts/export-icons.sh` to refresh [Waja.svg](../ui/apps/desktop/icons/Waja.svg) and [Waja-transparent.svg](../ui/apps/desktop/icons/Waja-transparent.svg). Both follow the browser’s light or dark colour scheme.

Both macOS packaging scripts optimize the bundled Rust executables for size (`opt-level = "s"`) and include English and Thai Chromium interface resources, including their regional variants. The cached Chromium distribution keeps all languages.

To package the app in a ULMO-compressed disk image, run `ui/scripts/dmg.sh` from the repository root. It builds a separate copy, verifies the image and writes the DMG and its SHA-256 checksum to `ui/target/release/`. Packaging uses Python 3 to collect dependency notices.

The script uses an ad-hoc signature by default. Set `WAJA_SIGN` to a local signing identity to sign the app and its helpers with the hardened runtime. The app and CLI share the same Waja home. The [Rune](https://github.com/anomalyco/rune) interface runs a separate `waja --isolated pipe 2` process per active chat. The app leaves `SSH_AUTH_SOCK` out of its environment, so the shell cannot use keys from your SSH agent.

Waja starts in English. Choose **English** or **ไทย** under **Settings → Language** or during setup. Waja saves this choice on your Mac. Switching languages leaves your drafts, existing conversations and voice model unchanged. If the desktop control panel or embedded browser is already open, close and reopen that panel to refresh its labels.

1. Launch Waja to open the main window. It fills the available desktop on first use and remembers later changes to size and position. Select a provider, model and working folder. Enter a key in the app if needed.
2. Type a task and press Enter. Read the command and working folder before approving it. Choose **Allow once** to allow a single request. You can also use Tab and Enter to choose a button. Enter in a text field never approves a command. [Four modes](permissions.md) decide what is asked. See [what the model can reach](permissions.md#what-the-model-can-reach).
3. Open the full window for chat history, settings and pending questions. Closing the window leaves Waja running in the background. An app signed with a certificate can also go on with its chats and scheduled work after you quit it, see [the keeper](waja-harness.md#13-ตัวดูแลงาน). The island appears during tasks and hides when idle. Choose **Quick panel** from the Waja menu bar icon to open it on demand, or **Quit** to end the app.
4. To continue in a terminal, open the chat menu and choose **Open in Terminal** and **Copy command**. Review the copied command and paste it in a terminal. It changes to the chat folder and resumes the same chat. **The terminal runs commands without asking for approval.**

## Projects and questions

The sidebar groups chats by working folder. Click **+** beside a project name to start a **New chat in project** without moving any existing draft. Click the name itself to collapse or expand the group. Hover over a project to see its path. Use the sliders beside **Projects** to switch between folders and a single list of recent chats.

The model names a new chat in English after its first message, whatever language you write in. It does this in a separate request without tools that uses provider tokens. A name you give is never replaced.

A file that a finished answer names in inline code, such as `chat.rs:12`, becomes a link when the file exists. Waja looks for the exact path first, then for a file of the project that ends with that name. Press it to view the file with its line numbers in the right pane. If several files share the name, choose one there. The view is read-only and shows text files up to 512 KB. Use the folder button to show the file in Finder. The search skips hidden folders, links, `node_modules` and `target`, and does not run when the working folder contains your home folder.

When the lead agent needs a decision it can use `ask_user` in the chat window. Click an option or press its number while outside the answer field. Some questions allow multiple selections. You can type a separate answer or add details to your selection. Press **Send** to continue, or **×** to skip the question. When it asks several things at once, a mark for each stands beside the question. Press **Next** or a mark to go from one to another. The answers are sent together at the end. Your chat draft stays separate. To return to a pending question, open **Needs attention** and select the chat.

A recommendation is never selected automatically. Answering a question grants no tool permissions. The agent cannot open a choice card in `dontAsk` mode or when prompts are disabled.

## Desktop settings in this source build

**Appearance** starts in **System** mode. Choose **Light** or **Dark** to keep that choice across launches. Select **System** again to follow the OS.

**Pairing** opens a separate Waja chat in your phone’s browser. The default mode uses a private IPv4 address on your local network. Use a trusted home network only. HTTP leaves messages and session credentials unencrypted on that network. For HTTPS or access across networks, enable the optional [Tailscale Serve](https://tailscale.com/docs/reference/tailscale-cli/serve) mode with both devices on the same tailnet.

1. Connect both devices to the same Wi-Fi. Configure a working folder, provider and model in Waja. Open **Settings → Pairing → Pair device** and allow local network access if prompted.
2. Scan the QR code with the phone camera and open the link. **Copy link** works for another browser. Keep the link private. It expires in five minutes and works once. **Refresh** invalidates the old invitation.
3. Compare the four digits on both screens and choose **Allow** on the computer only if they match. Otherwise choose **Reject**.
4. Send a message from the phone. The companion uses your configured model in the chosen working folder. It cannot browse old conversations or approve tool requests.

Close the invitation to cancel it. **Disconnect**, switching off **Remote access**, quitting Waja or 30 minutes without a message ends the session. **Keep screen active** prevents display sleep on macOS. If the phone cannot open the link, check local network permissions, the computer’s firewall and whether the Wi-Fi isolates devices from each other.

In the bundled Mac app, **Settings → Browser** imports bookmarks from a Chrome or Edge profile, Safari’s Bookmarks.plist, or a file you select. Choose Waja to load a previously exported bookmarks file. If macOS restricts access to a profile, choose an exported HTML, JSON or plist file instead. Waja imports HTTP and HTTPS links and titles, skips duplicates, and leaves cookies, passwords and browsing history in the source browser. The limit is 16 MB per file and 10,000 saved links. Use **Manage** or **Bookmarks** in the browser menu to search, open or remove them.

## Desktop control on macOS

Choose **Quick panel** from the Waja menu bar icon and click **Desktop control**, or press **Control + Option + D**. Drag the six dots to move the control bar. For typed commands, press ↑ or Return. Click the waveform once to speak in English, Thai or both. The task starts automatically when you finish speaking. Press Esc to cancel. Screen sharing and action approvals still apply.

- On first use, [Screen control permissions](desktop-control/setup.png) lists the macOS permissions. Click **Allow** for each one you want to grant. Screen Recording alone enables pointing. Add Accessibility for clicks, dragging and typing. Microphone is optional. The panel checks for changes and returns if required access is lost. Reopen it from **Permissions…** in the control bar menu.
- Click **Try Practice** in setup or open the menu at the top of the bar and choose **Practice** for an offline [seat picker](desktop-control/practice.png). Try `คลิก A4 แล้วคลิก A5` or `Three seats in row C`. On [Poster](desktop-control/poster.png), try `เปลี่ยนโปสเตอร์เป็นสีเหลือง วันที่ 24 สิงหาคม แล้วลากสติกเกอร์ไปบนแผ่นเสียง`. These examples use local rules. Rave plays a short loop. Export PDF opens a save dialog.
- Use **Choose target app** (overlapping windows) to bring a running app forward and require it to stay in front. Choose **Use frontmost app** to remove that restriction. Select a small region containing only the target. Other windows overlapping that region can appear in the image.
- **Local OCR** reads visible labels on the Mac. Choose a display or drag a region and use exact names such as `คลิก Settings แล้วคลิก Appearance`, `ชี้ Save`, `ลาก A ไป B` or `find then type "Sunset Ridge"`. Recognition depends on the text and languages supported by Vision. Ambiguous matches stop the task.
- **Single** asks Waja's configured vision model for the next step. **Dual** sends two requests to the same model with separate prompts. Review the first image and app name before sharing. Switching apps or changing the detected window stops sharing. Resuming after takeover requires a new preview. Each request includes the current screenshot of the selected region, the command and recent actions. Each task runs for up to 12 steps. Check for private information before starting. A local text match can resolve a location disagreement after [manual review](desktop-control/review.png). Other disagreements stop execution.
- Screen Recording is needed to read other apps, Accessibility to control them and Microphone for dictation. Practice with text needs none of these. The selected region limits screenshots and pointer coordinates. **Keys and text go to the focused app**. Check the application, field, blue target and text before approving. Screen changes can invalidate a proposal. Leave confirmation on for sensitive work.
- Choose **Point only** to see the first target without clicking or typing. **Smart** permits automatic practice clicks and a small set of explicitly requested, uniquely matched navigation labels. It cannot verify what an app will do when clicked. Move your mouse away from the panel during work to take over, or press Stop. Press Esc to interrupt and twice in one second to exit. Global Esc requires Accessibility.

Open the [browser test board](desktop-control/check.html) locally in Chrome and crop to the board. Try `คลิก START แล้วคลิกช่องข้อความภาษาไทย แล้วพิมพ์ สวัสดีครับ` and `ลาก GOLD ไป DROP`. Check the click count, exact text and drop result on the page. RESET clears the board.

Run `ui/scripts/control-test.sh` on Apple silicon for the offline controller tests. Pass an existing absolute directory as the first argument to save panel snapshots there. After building the app, `WAJA_LIVE=1 ui/scripts/control-test.sh` also makes two pairs of vision requests with synthetic seat maps using the provider configured in the Waja home. This can incur API charges.

## Chat workspace

During a [longer task](../ui/shots/window-plan-dark.png) the chat reads as an account of the work. Waja says what it found and what it does next, and between these notes each row tells in a few words what was done, such as **Line up every microphone press with the permission question** or **Edited 3 files +6 -3**. Click a row to see the commands, output and status. The words come from the model. The approval card always shows the command itself.

For a task of three or more steps the model writes a plan. The card above the last row shows which steps are done, running or still to do. The card goes away when all of them are done or the turn ends. Set `"todo": false` in the config to turn plans off.

A turn that changed files ends with [a card of these files](../ui/shots/window-changed-dark.png). **View changes**, or a click on a file, shows the changed lines [beside the chat](../ui/shots/window-changes-dark.png). **Undo** puts the files back as they were before the turn, and **Redo** changes them again. Undo refuses, and touches nothing, when one of the files was changed since. It covers what the file tools did. What a command did to files is not known, so the card then says that some changes may not be listed. After an undo in the running session the model is told of it with your next message.

The last row shows what runs now and how long the turn has taken. Click it to see the command. Waiting for a shell result does not count as another command.

A [**Thought**](../ui/shots/window-thinks-dark.png) row shows where the model reasoned before it answered or used a tool, with the latest heading of that reasoning beside it. Click it to read the text. It appears only when the provider sends its reasoning. Waja saves that text with the chat, as it did before, and never puts it into an answer, the log or a paired phone. The words of whatever is running shimmer until it ends. Turn on **Reduce Motion** in macOS to keep them still.

**Stop** marks interrupted steps as **Stopped** and keeps any output already received. **Continue** resumes the conversation. A command that returned an error still shows **Failed**.

When the agent finishes, [**Worked for …**](../ui/shots/window-recap-dark.png) folds the activity above the final answer. Click it to [review the steps](../ui/shots/window-log-dark.png). If you scrolled up to read, the activity stays open. Older conversations without timing data show **Work details**.

Click the model, elapsed time and **tok/s** under an answer to inspect that turn. Click the counter at the top right for the [Context panel](../ui/shots/window-context-dark.png) across the chat. A map shows [what fills the last request](../ui/shots/window-context-part-dark.png): thinking, commands, files, messages, skills, tools and rules. Click a part to pick it out and to list the largest things in it. Switch the chart between Added, Total and Cache to see every lead request of the chat. [**Raw**](../ui/shots/window-context-raw-dark.png) shows the last request piece by piece in the order in which it was sent, with the text of each. The button beside it saves the numbers as JSON.

- **Context** shows the latest lead input against the capacity advertised by the provider. The split into parts is an estimate from the size of each text, with a fixed weight for each image. If it is too high it is scaled down to the count of the provider, and if it is too low the rest shows as **Unattributed**. The tick on the bar is where Waja summarizes the chat. Cache hit is the fraction of input tokens served from cache across lead requests reporting both counts.
- **Session total** sums input and output for recorded requests, including workers, corrections, reviews and permission checks. Repeated context counts again on each call. Cached input and reasoning output are already included. A dash indicates missing data and ≥ marks a partial total.
- **Speed** divides generated tokens by time spent streaming, using full request time for buffered replies and hidden reasoning. The footer measures the lead. Team rows combine generation times across calls, including each worker’s reviews. The elapsed time under the answer also includes tool execution and waits.
- Expand an agent to see model calls and requested tool names. A request may have been denied. Check the activity log for execution status. Only completed turns with a saved answer retain these metrics after reopening.

Waja automatically summarizes older exchanges when the next request reaches **85% of the context window** by default. In the desktop app, open [**Settings**](../ui/shots/window-settings-dark.png) and set **Auto-compact at** to a whole percentage from 1 to 100. Use the presets on wide screens or adjust by one point with **−** and **+**. The app saves this preference for future messages across chats. Changing it leaves any running request alone. Waja keeps the current request, recent exchanges and system instructions. It can also retry after a context overflow.

To summarize now, wait for a reply and select [**+ → Compact Context**](../ui/shots/window-add-dark.png). Your draft and attachments stay in the composer. Waja [shows progress in chat](../ui/shots/window-compacting-dark.png) and marks the result as **Context compacted** or [**Context automatically compacted**](../ui/shots/window-compacted-dark.png). It skips a manual request when there is too little new text and keeps the current context if the summary would be longer. The original transcript stays available. Saved chats keep a separate `context-summary.json` for resuming. The checkpoint records up to 20 background terminals and 20 workers, with job IDs and status. Waja compares them with live jobs on each request. A reused terminal number does not revive an earlier job. `no_longer_active` means Waja can no longer track the job and cannot infer its exit status.

Summaries use the selected model, and a tool it calls does not run. When the last reply shows that the provider cached the request within the past five minutes, Waja asks for the summary behind that same request so the cached part is billed at the cache rate. Otherwise, or if that brings no usable summary, it sends the shortened text of the conversation without tools. The extra calls may incur charges. Look for **Context summary** among the calls of the agent in the Context panel. The input gauge updates on the next reply.

The trigger uses the last reported input count plus estimated additions, or a local estimate when counts are unavailable. Set `context_window` to a positive token limit in Waja's config to override the model capacity. Without a client hint, Waja looks up capacity in the provider's model list as the chat grows and falls back to 32,768 tokens if unavailable. A very large individual request or attachment may still exceed the window. Summaries can omit details, especially from large outputs and old images.

In a wide window, choose [Agents](../ui/shots/window-agents-dark.png) for one assistant or [Create team](../ui/shots/window-team-dark.png) for a team. Add the task below the editable team line and press **Send**. The choice applies to this message. Removing the team line leaves an ordinary chat message. [Marketplace](../ui/shots/window-market-apps-dark.png) connects apps such as Notion and Linear, and sets for each of their tools whether agents may use it, ask first, or not see it at all. It also adds [agents](../ui/shots/window-market-agents-dark.png) and [skills](../ui/shots/window-market-skills-dark.png) from a link to GitHub or a folder, and [shows every file](../ui/shots/window-market-review-dark.png) before anything is installed. That check does not tell whether the instructions in them are good: read them first. A new chat shows eight example tasks. Under **Appearance** you can change the theme and hide the chat wallpaper. Appearance choices last until the app quits.

A [**room**](../ui/shots/window-room-dark.png) is one folder and one board for up to eight agents. Call them with `@`; whoever is the lead answers when you call nobody. Agents may ask each other, and only your words count as a request at the approval gate. [**Room settings**](../ui/shots/window-room-settings-dark.png) open beside the board: instructions for every agent of the room, what happens when one does not answer, how many work at once, who may use the browser, more folders and the members. A room can keep a [memory](../ui/shots/window-room-settings-notes-dark.png): a note that an agent proposes reaches no prompt until you keep it. [Messages at a time you set](../ui/shots/window-room-settings-routines-dark.png) come to the board by themselves, with the rights of your last message there. In the browser of a room an agent opens only an address from your own message, or a local server you asked it to run.

Open the [+ menu](../ui/shots/window-add-dark.png) for quick prompts, pictures and files, or drop files onto the chat. Review the list and remove unwanted items before pressing Send. Waja reads up to 8 regular files on submission (8 MiB total, including up to 256 KiB of UTF-8 text). It sends text and PNG, JPEG, GIF or WebP images to the provider as part of the chat and keeps them in the conversation history. Images require a compatible model. Other binary files are referenced by local path, which the provider will see. Only attach material you intend to share.

The [mode menu](../ui/shots/window-modes-light.png) next to **+** also opens the team picker and Swarm settings. Each open chat remembers its mode. Messages queued with a different mode start a separate turn.

- **Build** uses the usual tools and approvals. This is the default.
- **Plan** allows the built-in `read`, `glob` and `grep` tools in the workspace. The client can also enable `ask_user`. A Plan request starts no workers, even with a team header. Switch to Build to make changes.
- **Goal** checks a proposed final answer against the objective, visible conversation and tool results. The same model reviews it in a separate request with no tools. Only the accepted answer or a pause reason is published. Each review adds model usage, recorded as `review`. The team leader owns the goal. Workers retain their own existing reviews.

The [model picker](../ui/shots/window-picker-light.png) lists models from the configured provider. Choose a model for the current chat without changing the saved default. **More models** includes additional models and setup. Workers inherit the selection. Queued messages with different model settings start separate turns.

For Chat Completions and the models of your ChatGPT plan, **Effort** offers Auto (use the provider default), Low, Medium, High and Extra (`xhigh`). New chats go on with the effort last chosen for the model. **Fast mode** requests priority service and may cost more; a ChatGPT plan has none. Providers may ignore or reject unsupported options.

[Command groups](../ui/shots/window-steps-dark.png) start collapsed. Expand a group to see its steps, then select one step to see its input and output. A group of one described command opens to both at once.

The [split button](../ui/shots/window-browser-dark.png) opens or folds the right pane. Drag either divider to resize, or drag toward its outside edge to fold. The sidebar starts at 236 points (minimum 216). The right pane starts at 42% of available width (360–530 points for Files and Browser). Expand fills the Waja window. Use Restore to return to the split, or Escape when focus is in Waja. Closing with × ends the browser view.

In the macOS bundle, click an HTTP(S) link in chat or ask for a website, for example `เปิดเว็บ https://example.com`. For `run the web app`, the agent is instructed to verify the server first and return the actual loopback URL. The active chat previews it when the answer finishes. Terminal output and restored messages do not trigger navigation.

Select files and click a name to add its path to the draft. This action does not upload the file. In the macOS bundle, choose **เบราว์เซอร์**, enter an HTTP or HTTPS address and press Return. Chromium runs inside the pane. Use the arrows, reload, or the external-browser button. A website has no bridge to the agent or its approvals. The web demo and unbundled builds use the system browser.

The macOS arm64 bundle downloads a pinned [CEF distribution](https://cef-builds.spotifycdn.com/index.html), verifies the archive, and signs the framework, browser module and sandbox helpers. The runtime checks the C API hash. Run `ui/scripts/cef-smoke.sh ui/target/Waja.app` to test the packaged engine against two loopback pages using a temporary copy. The shared UI has a single Rune native slot. If Rune changes its macOS container class, check the adapter in `ui/apps/desktop/Browser.m` before updating the pin.

## English and Thai dictation

Click the microphone icon in the composer and allow the microphone when prompted. A live transcript appears beside the waveform and can change as you speak. Press Esc or click × to cancel, or use the arrow to finish early. Waja listens to the input chosen in the system’s sound settings. If that microphone gives no sound at all for two seconds, as a muted Bluetooth headset does, Waja goes on with the Mac’s own microphone, including what it heard meanwhile, and says so. Sounds without words do not end the recording. After an update macOS may ask for the microphone again: allow it first, then speak. The default Lomasub-open model (299 MB) detects English and Thai per speech segment. Try switching languages in the same message. Use **Settings → Shortcuts → Voice input** to download it, choose a shortcut, set the silence delay or add word hints. Tap Option+Space for automatic silence detection, or hold it while speaking. The final transcript sends automatically. If the chat changes or cannot receive the message, Waja keeps the transcript for review. Speech cannot approve commands. The optional Thai reply voice starts off.

Recordings stay in memory in the helper. The chat receives the transcript and matching word hints. Any text or attachments in the composer stay in your draft. The app keeps models under `~/Library/Application Support/Waja/Models` and voice preferences, the dictionary and aggregate correction counts in `voice.json` beside that directory.

The bundle script verifies the native sherpa-onnx archive. For direct Cargo builds and offline UI tests on Apple silicon, prepare that archive first and set `export SHERPA_ONNX_LIB_DIR="$(ui/scripts/speech-native.sh)"` from the repository root. Cache dependencies with `(cd ui && cargo fetch --locked)` before going offline.
