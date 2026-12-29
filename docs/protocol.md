# Protocol for front ends

[Back to the README](../README.md)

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

`--isolated` is required. The desktop sends `approve=auto` by default, or one of the [chat permission modes](permissions.md). A trusted host can supply a final `permissions=<JSON>` argument with the settings instead. For legacy clients, `approve=changes` asks before everything that is not a known read, `approve=all` asks before every call, except one that only waits for a running command or resets a shell, and without it nothing is asked. The first line Waja writes is always `session`, with the id of the chat, `protocol: 2` and the `features` it has (today `approve`, `queue` and `turn_access`). Then the front end can send:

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
