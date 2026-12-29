# Permissions

What runs by itself, what is asked for and what never runs. [Back to the README](../README.md)

The picker has four modes: **Manual**, **Accept edits**, **Auto** and **Full access**.

## Full access

Select **Full access** in chat or in **Settings → Permissions** and confirm once. Waja then runs every command and reads, writes or deletes any file without permission prompts or approval checks, inside and outside the project, unless one of your [permission rules](#permission-rules) denies it or asks first. The desktop app remembers the choice after a restart and does not ask again. It applies to new messages in all chats and their workers. Running and queued tasks keep their original permissions, except the task you confirm it for. Choose another mode to turn it off. The agent can still ask what you want when a decision is yours. A tool of an app that is set to ask first in the Marketplace still asks. A terminal command can change that setting, and Full access lets such a command through.

**Risk of data loss or disclosure.** The agent and its workers can run arbitrary programs, send data and read, overwrite or delete any file your account can access, including outside the project. Only use this in an environment you trust. System permissions, command failures, cancellation and separate Waja Control confirmations still apply.

กด **Full access** ในแชท หรือไปที่ **ตั้งค่า → การขออนุญาต** แล้วยืนยันครั้งเดียว มีผลกับข้อความใหม่และเอเจนต์ย่อยทุกแชทจนกว่าจะเลือกโหมดอื่น เว้นแต่[กฎของคุณ](#permission-rules)ห้ามหรือให้ถาม เอเจนต์สามารถแก้ไขหรือลบไฟล์นอกโปรเจกต์และส่งข้อมูลออกไปได้ตามสิทธิ์ของระบบ

Settings saved by an earlier version become one of the four modes. Full access that still asked about some steps returns to Auto until you confirm it anew. **Allow all commands and files** becomes Full access. Plan and Don’t ask become Manual. **Run without prompts** is gone.

For a trusted `pipe 2` host, the setting is `permissions.allowAllCommands: true` with `defaultMode` set to `auto` or `bypassPermissions`. It defaults to off, and `bypassPermissions` alone keeps the narrower checks for such a host. A disabled Full access mode, a required prompt policy or custom shell rules disable this option. Full access then follows those settings. Chat messages and tool arguments cannot grant it.

## Standard permission checks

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

When Waja cannot read this file, because of one comma too many for example, it asks before every step. A list with rules that it cannot read denies instead. In both cases your file is kept as `settings-unread.json` in the same folder, and a note in the sidebar and in [**Settings → Permissions**](../ui/shots/window-settings-unread-light.png) says so until you mend it and name it `settings.json` again, or delete it.

These checks apply to chat tool invocations. They cannot constrain a program once it starts, protect against every unexpected shell behavior, or replace macOS permissions. Waja Control retains its own screen-sharing and action confirmations.

## Working without interruptions

For a long task, choose **Auto**. It stops only for the steps in [the table below](#commands-that-need-a-separate-decision). Set `permissions.denyInsteadOfPrompting` to refuse those steps as well. The agent can then finish independent work and report what remains. An unattended job cannot switch to Full access mid-run.

The file tools `read`, `write`, `edit`, `glob`, `grep` and `revert` reach files outside the project. Manual and Accept edits ask you for each such call. Auto asks only for files that may hold keys, the settings of the Waja app, `.git` and `.waja`, and places whose files start programs. Full access asks only when a [permission rule](#permission-rules) says so. In every other mode the file tools refuse Waja's own home folder. When a path leads somewhere else through a link, the card shows the real place. Plan and Don’t ask refuse files outside the project.

Auto and Full access recognize [local inspection commands](command-catalog.md) across projects in any programming language. Waja checks the whole pipeline, arguments and paths. Project builds, tests and edits can run code and still go through the selected mode's checks. See [the Waja permission guide](command-research.md) for examples and limits.

For finite commands that outlast the first wait, the agent can call `terminal` with only the same session number, for example `{"session":0}`. For a job of minutes it sets `wait_seconds`, from 1 to 540, with the command or with the session number. The call then stays until the job ends, asks a question or the time is up. The first long wait also comes back once after a minute if the job has printed something, so the agent can end one that goes wrong. Waja keeps the exit status even if the command finished silently between waits. A pending command still needs a result before the agent can report success.

In all modes, the agent handles routine, reversible choices within your request. It asks for a preference when you request a choice or a missing decision materially affects the result or safety. A reply to a question never grants tool permissions.

In **Auto**, Waja checks the whole shell call before running any part of it. When you deny a call, the agent receives the reason and can try a narrower, permitted method or finish independent work. Explicit ask rules can still require a decision. Questions about what you want and macOS system permissions remain separate.

The chat shows why an operation stopped or returned incomplete results. **Skipped** covers an unconfirmed or unsupported operation that never started. **Blocked** means the user or a permission rule prevented execution. **Partial** means a disk check returned usable measurements along with errors. **Failed** covers a disk check that errored without usable measurements, or another tool error. Expand a group to see each outcome and the tool response. Waja records outcomes separately from the conversation sent to the provider.

Auto and Full access run read-only disk checks through the terminal, including outside the project. With **Always ask** off and no custom shell rules, commands such as `df -h / ~` and `du -sh -- ~/* ~/.[!.]* 2>/dev/null | sort -hr | head -25` run without an approval card. For a read-only search try `find ~/Downloads -maxdepth 2 -type f -size +100M | head -20`. Use literal search roots and quote name patterns. Waja checks the entire request before running a separate `find` for each root. Grouped alternatives keep their `-prune` behavior and the combined results share a single pipeline limit. External searches omit common credential stores and do not follow links during traversal. For a name search piped to `xargs du -sh`, Waja passes the matching paths directly to `du` in batches, including names with spaces. Broad size listings retain protected totals and omit their paths. Actions such as `-exec`, `-delete` and writing results to a file do not qualify for this permission. Waja checks the complete sequence and runs supported commands in a clean subshell, so `cd ~` leaves the next command in its original folder. Terminal output can include filenames and paths sent to the model. For supported disk checks Waja counts access errors, missing paths and other diagnostics separately, even when the command suppresses standard error. The agent continues with the available measurements and notes any gaps. Inaccessible folders, snapshots and shared blocks can affect reported sizes. Review candidates before deleting anything.

For example, combining an environment dump with a folder listing can block both. The agent can check one exact uppercase variable name with `env_status` and list the directory separately. The tool reports only whether the value is nonempty in the Waja session. It does not list variables, read credential files or return values. It is available in Auto and Full access with Always ask off and no custom shell rules.

A presence check such as `printenv SERVICE_TOKEN` is redirected to `env_status` without exposing the value. Adding a deletion, file read, write redirect or script to a storage check makes the combined command ineligible for automatic disk inspection.

For a local site preview, Waja directs the agent to use a separate terminal session with `background=true`, bind the server to `127.0.0.1`, serve only the requested public subdirectory and verify the URL from another session. In Auto and Full access, an uninspectable detached launch with `nohup` or `&` is skipped as a whole and the agent gets instructions for the supported workflow. Always ask and shell rules still take precedence. A site outside the allowed folders requires separate access.

## Approvals for one task

The [approval card](../ui/shots/window-asks-dark.png) shows the active permission mode. **Allow once** covers just the displayed step. **Allow for this task** covers routine steps in the same agent until the turn ends, you stop it or a new request enters the conversation. The grant does not change the saved mode or extend to other agents.

Denying a prompt also refuses identical retries in that task, including simultaneous duplicates. A change of tool, arguments, working directory or review reason requires a fresh decision. The next task starts with a clean slate. **Allow once** never carries over to another call. **Always ask** and matching explicit ask rules still apply to each call.

For inline Python edits, Waja recognizes a standalone, quoted here-document run from the project root, optionally preceded by `cd` to that root. It checks literal filenames in `open()` calls and a small set of text operations. Auto runs each recognized edit and can also check a single quoted `python3 -c` text edit. Run verification in a separate call. Full access covers both forms of recognized local text edits, whether selected before sending or confirmed during an Auto task. In Manual and Accept edits, the first matching here-document requires a decision. Select **Allow for this task** on that card to include subsequent matching here-documents in the same task. Ordinary task approvals alone do not grant this access. Always ask, custom shell rules, ambiguous scripts and protected operations keep their separate checks. Only approve scripts you trust. Python runs with your account’s permissions.

Auto runs the built-in `memory` and `revert` tools directly. Saving or forgetting project and global notes and restoring a snapshot require no approval or model permission check. Waja still checks the workspace and refuses to overwrite later file changes. **Always ask** takes precedence. Manual requests one-time approval for changes. Plan and Don’t ask refuse changes.

## Commands that need a separate decision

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

The [scanner](../crates/ext/src/gate/shell.rs) checks visible command names and path arguments. It cannot predict what an executable, alias, glob or script will do.

## Permission rules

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
- **`ask`**: you are asked for each call, also in Auto and Full access. [The card](../ui/shots/window-ask-rule-light.png) names the rule and its file, and has no button for the whole task. Where nobody can answer (a terminal session, Don’t ask, `denyInsteadOfPrompting`) the call is refused.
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
- [**Settings → Permissions**](../ui/shots/window-settings-rules-light.png) (สิทธิ์การทำงาน) shows the rules in the settings of the app and every file with its rules. `waja query permissions` prints those of the files as JSON.
- A rule that Waja does not understand is skipped and shown there with the reason. A terminal session tells of it when it starts.
- When [a file cannot be read](../ui/shots/window-settings-rules-broken-light.png), nobody knows what it forbids. Every call is asked for until you mend it, and refused in a terminal session. With a mistake in the JSON of `~/.waja/config.json` itself Waja does not start, and names the line.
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

## What the model can reach

- The commands of the model run in a real shell, as you. There is no sandbox. In a terminal session, and in `pipe` without a number, Waja does not ask before a command runs. What your [permission rules](#permission-rules) deny or ask about is refused.
- With `pipe 2 approve=...` the front end asks you before a command runs. That is a question of the screen, not a sandbox: it is not part of the chat, so the same chat opened in a terminal does not ask. The terminal does not ask at all, and refuses what a permission rule asks about.
- That shell has the environment Waja was started with, and the values of the `.env` files Waja read. The keys of your providers are among them, so the model can read them.
- What a command prints goes into the conversation, which is sent to the provider with the next request, and into the saved chat when there is one.
- A project folder you trust can change the settings, among them the address that the key of a provider is sent to. Trust only folders whose `.waja` you have read.
- A relative `WAJA_HOME` is taken from the working folder, so the home, with its trust, settings and `.env`, would come from the folder you work in. Give an absolute one.

### Known limits of `approve`

This section describes the legacy CLI options. For desktop behavior see [Chat permissions](permissions.md).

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
