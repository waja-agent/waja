# Waja

Waja is a terminal coding agent written in Rust. You talk to a model in your terminal. The model can run commands in a real shell and read the results. Waja is a port of the a0lite agent: a small kernel with hook points, and every feature built as an extension on top of it.

## Status

P1 (the kernel) is built, but it is not declared done. The details are in `docs/p1-results.md`.

Verified:

- The offline suite and the gate pass on macOS arm64: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`. No test touches the network unless `WAJA_LIVE=1`.
- A turn with several tool calls runs end to end and resumes, in an offline test (`a_turn_with_several_tool_calls_runs_end_to_end_and_resumes`).
- The `anthropic` and `gemini` providers pass their offline tests.
- Release build, macOS arm64: 5.9 MB binary, about 8.5 MB peak memory and about 6 ms per start for `waja help` (the first start after a build took 0.52 s).
- Linux aarch64: the whole test suite passes in a container, with Rust 1.100.1.

Open:

- One real task against a LiteLLM proxy, and the recorded cassette of that run. Both wait for the owner of the proxy.
- `anthropic` and `gemini` are written from the official documentation and tested offline against it. They have not been run against the live API.
- Linux x86_64 has not been run.

## Build

```bash
cargo build --release -p waja-cli
```

The binary is `target/release/waja`. The toolchain is pinned to Rust 1.100.1 by `rust-toolchain.toml`. Supported: macOS arm64, Linux x86_64 (not yet run, see Status) and aarch64. There is no Windows support.

Before a commit:

```bash
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## Set up a provider

Waja keeps its settings and chats in `~/.waja`. Set `WAJA_HOME` to use another folder.

### LiteLLM (the first choice)

Point Waja at your own LiteLLM proxy and pick a model:

```bash
waja provider litellm <url-of-your-proxy>
waja models
waja model <id>
```

`waja models` lists what the proxy offers. Give the key in one of two ways:

- the environment variable `LITELLM_API_KEY`, or
- a line `LITELLM_API_KEY=...` in the file `.env` in `config/.waja/` of the Waja home (`~/.waja/config/.waja/.env`; make the folder if it is not there). A variable that is already set in the environment is not replaced by the file.

Set the key yourself, in your own terminal or editor. Do not put it on a command line, in a config file under version control, or in a chat.

### Other providers

`waja provider` shows the current provider. `waja provider <name>` selects one of the presets that ship with Waja. The key of a provider is read from `<NAME>_API_KEY` (upper case, every character that is not a letter, a digit or `_` becomes `_`).

- `anthropic` (`ANTHROPIC_API_KEY`) and `gemini` (`GEMINI_API_KEY`): written from the official documentation and tested offline against it. Not yet run against the live API.
- Chat-completions providers: `openrouter`, `venice`, `openai`, `groq`, `deepseek`, `mistral`, `xai`, `together`, `fireworks`, `cerebras`, `nvidia`, `huggingface`, `moonshot`, `alibaba`, `zai`, `minimax`, `deepinfra`, `sambanova`, `vercel`, `opencode`, `opencode-go`. They ship as presets and have never been run against their live APIs.
- Local servers: `ollama`, `lmstudio`, `llamacpp`, `vllm`. Give the address with `waja provider <name> <url>`.
- `custom`: any chat-completions endpoint. Give the address with `waja provider custom <url>`.

## Use

```bash
waja                          # a session in the terminal
waja resume                   # list saved chats
waja resume <id>              # go on with a saved chat, in a session
waja trust                    # trust the project folders found from here upward
```

`waja` with no arguments starts a session. On a terminal (input and output both) Waja shows a prompt, creates a chat, saves it, and redraws a saved chat when you resume it. With piped input there is no prompt: Waja reads one message per line and answers each one, and it does not create or save a chat unless you pass `--isolated`. A piped `waja resume <id>` goes on with that saved chat and saves to it: the lines you send and the conversation are added to it, but what Waja writes back is not added to its scrollback. You type one line at a time. Commands start with `/` in a session: `/help` lists them, `/exit` leaves, `/new` starts a new chat, `/stop` or Ctrl+C interrupts the answer that is being made, `/cwd`, `/model`, `/provider`, `/models`, `/terminals`, `/cleanup <days>`.

A project folder is a folder, from the working folder upward, that holds an `AGENTS.md`, a `.waja` folder or `.agents/skills`. Two do not count: the `.waja` that is Waja's own home, and `.agents/skills` in your own home folder. What a project folder brings is used only when you trust it. At every start, until you decide, Waja says on one line which project folders you have not decided on, and skips them. `waja trust` trusts every project folder from the working folder upward; `waja trust off` takes that back, and then they are skipped without a word.

For a program that drives Waja, `waja --isolated pipe` reads from piped input and talks in JSON lines: one turn, which the program can steer and stop. It refuses to run without `--isolated`, or when input is a terminal. `--isolated` keeps the overrides, settings and secrets in the chat. `--config='{"model":"..."}'` overrides settings for one process.

## What the model can reach

- The commands of the model run in a real shell, as you. There is no sandbox, and Waja does not ask before a command runs.
- That shell has the environment Waja was started with, and the values of the `.env` files Waja read. The keys of your providers are among them, so the model can read them.
- What a command prints goes into the conversation, which is sent to the provider with the next request, and into the saved chat when there is one.
- A project folder you trust can change the settings, among them the address that the key of a provider is sent to. Trust only folders whose `.waja` you have read.
- A relative `WAJA_HOME` is taken from the working folder, so the home, with its trust, settings and `.env`, would come from the folder you work in. Give an absolute one.

## Limits of P1

- Input is plain line reading. The text of the model and its tool calls are shown as plain text: no input box, no markdown, no status line. A pasted text of several lines becomes one message per line.
- You choose the provider and model with `provider` and `model`, and see model names with `models`. There is no dialog to choose from yet. `--config` holds for that process only and does not follow into `/new` or `/resume`.
- A project folder you have not trusted is skipped; Waja names the folders you have not decided on at every start until you decide, and one you refused with `waja trust off` is skipped silently. You trust folders with the `trust` command (every project folder from the working folder upward); nothing asks you.
- There is no compaction. A chat that grows past the context of the model gets an error from the provider, and you start a new chat.
- You cannot send a message while the model works. Interrupt with Ctrl+C or `/stop`.
- `/cleanup` deletes old chats without asking, and `resume` without an id only lists them.
- If the model answers with nothing, the turn ends quietly.
- The `body` setting of a model is not used yet.
- You cannot set the reasoning level. The default of the model is used.
- External plugins do not run yet, and there is no socket for `--session=`.

## Origin and licence

Waja is a port of a0lite, which is MIT licensed and copyright Agent Zero, s.r.o. Waja is its own product and is not Agent Zero. It is under the MIT licence; `LICENSE` keeps the copyright line of Agent Zero, s.r.o.
