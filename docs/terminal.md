# Waja in the terminal

[Back to the README](../README.md)

```bash
waja                          # a session in the terminal
waja resume                   # list saved chats
waja resume <id>              # go on with a saved chat, in a session
waja trust                    # trust the project folders found from here upward
```

`waja` with no arguments starts a session. On a terminal (input and output both) Waja shows a prompt, creates a chat, saves it, and redraws a saved chat when you resume it. With piped input there is no prompt: Waja reads one message per line and answers each one, and it does not create or save a chat unless you pass `--isolated`. A piped `waja resume <id>` goes on with that saved chat and saves to it: the lines you send and the conversation are added to it, but what Waja writes back is not added to its scrollback. You type one line at a time. Commands start with `/` in a session: `/help` lists them, `/exit` leaves, `/new` starts a new chat, `/stop` or Ctrl+C interrupts the answer that is being made, `/cwd`, `/model`, `/provider`, `/models`, `/terminals`, `/cleanup <days>`.

A project folder is a folder, from the working folder upward, that holds an `AGENTS.md`, a `.waja` folder or `.agents/skills`. Two do not count: the `.waja` that is Waja's own home, and `.agents/skills` in your own home folder. What a project folder brings is used only when you trust it. At every start, until you decide, Waja says on one line which project folders you have not decided on, and skips them. `waja trust` trusts every project folder from the working folder upward; `waja trust off` takes that back, and then they are skipped without a word.

For a program that drives Waja, `waja --isolated pipe` reads from piped input and talks in JSON lines: one turn, which the program can steer and stop. It refuses to run without `--isolated`, or when input is a terminal. A front end that shows many turns of one chat uses `pipe 2`, see the [protocol](protocol.md). `--isolated` keeps the overrides, settings and secrets in the chat. `--config='{"model":"..."}'` overrides settings for one process.

## Known limits

- Input is plain line reading. The text of the model and its tool calls are shown as plain text: no input box, no markdown, no status line. A pasted text of several lines becomes one message per line.
- You choose the provider and model with `provider` and `model`, and see model names with `models`. There is no dialog to choose from yet. `--config` holds for that process only and does not follow into `/new` or `/resume`.
- A project folder you have not trusted is skipped; Waja names the folders you have not decided on at every start until you decide, and one you refused with `waja trust off` is skipped silently. You trust folders with the `trust` command (every project folder from the working folder upward); nothing asks you.
- In a terminal session you cannot send a message while the model works. Interrupt with Ctrl+C or `/stop`. A front end can, see the [protocol](protocol.md).
- `/cleanup` deletes old chats without asking, and `resume` without an id only lists them.
- If the model answers with nothing, the turn ends quietly.
- The `body` setting of a model is not used yet.
- You cannot set the reasoning level. The default of the model is used.
- External plugins do not run yet, and there is no socket for `--session=`.
