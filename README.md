# Waja

Waja is a terminal coding agent written in Rust. You talk to a model in your terminal. The model can run commands in a real shell and read the results. Waja is a port of the a0lite agent: a small kernel with hook points, and every feature built as an extension on top of it.

## Status

P1 (the kernel) is built, but it is not declared done. The details are in `docs/p1-results.md`.

Verified:

- The offline suite and the gate pass on macOS arm64: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`. No test touches the network.
- A turn with several tool calls runs end to end and resumes, in an offline test (`a_turn_with_several_tool_calls_runs_end_to_end_and_resumes`).
- The `anthropic` and `gemini` providers pass their offline tests.
- Release build, macOS arm64: 5.9 MB binary, about 8.5 MB peak memory and about 7 ms per start for `waja help`.
- Linux aarch64: the whole test suite passes in a `rust:1.98` container.

Open:

- One real task against a LiteLLM proxy, and the recorded cassette of that run. Both wait for the owner of the proxy.
- `anthropic` and `gemini` are written from the official documentation and tested offline against it. They have not been run against the live API.
- Linux x86_64 has not been run.

## Build

```bash
cargo build --release -p waja-cli
```

The binary is `target/release/waja`. The toolchain is pinned to Rust 1.98.0 by `rust-toolchain.toml`. Supported: macOS arm64, Linux x86_64 and aarch64. There is no Windows support.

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
- a line `LITELLM_API_KEY=...` in the file `.env` in `config/.waja/` of the Waja home (`~/.waja/config/.waja/.env`).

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
waja resume <id>              # go on with a saved chat
waja trust                    # trust this project folder
```

A session starts when both input and output are a terminal. You type one line at a time. Commands start with `/` in a session: `/help` lists them, `/exit` leaves, `/new` starts a new chat, `/stop` or Ctrl+C interrupts the answer that is being made, `/cwd`, `/model`, `/provider`, `/models`, `/terminals`, `/cleanup <days>`.

A project folder with an `AGENTS.md`, a `.waja` folder or `.agents/skills` is used only after you run `waja trust` in it.

For a program that drives Waja, `waja --isolated pipe` reads from piped input and talks in JSON lines: one turn, which the program can steer and stop. `--isolated` keeps the overrides, settings and secrets in the chat. `--config='{"model":"..."}'` overrides settings for one process.

## Limits of P1

- Input is plain line reading. The text of the model and its tool calls are shown as plain text: no input box, no markdown, no status line. A pasted text of several lines becomes one message per line.
- You choose the provider and model with `provider` and `model`, and see model names with `models`. There is no dialog to choose from yet. `--config` holds for that process only and does not follow into `/new` or `/resume`.
- A project folder that is not trusted is skipped, with one line to say so. You trust it with the `trust` command; nothing asks you.
- There is no compaction. A chat that grows past the context of the model gets an error from the provider, and you start a new chat.
- You cannot send a message while the model works. Interrupt with Ctrl+C or `/stop`.
- `/cleanup` deletes old chats without asking, and `resume` without an id only lists them.
- If the model answers with nothing, the turn ends quietly.
- The `body` setting of a model is not used yet.
- You cannot set the reasoning level. The default of the model is used.
- External plugins do not run yet, and there is no socket for `--session=`.

## Origin and licence

Waja is a port of a0lite, which is MIT licensed and copyright Agent Zero, s.r.o. Waja is its own product and is not Agent Zero. It is under the MIT licence; `LICENSE` keeps the copyright line of Agent Zero, s.r.o.
