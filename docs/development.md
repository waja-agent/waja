# Building and testing

[Back to the README](../README.md)

## Build

```bash
cargo build --release -p waja-cli
```

The binary is `target/release/waja`. The toolchain is pinned to Rust 1.100.1 by `rust-toolchain.toml`. Supported: macOS arm64, Linux x86_64 (only run in emulation so far, see Status) and aarch64. There is no Windows support.

Before a commit:

```bash
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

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

## Status

The [kernel](p1-results.md) and [Mac app](m1-results.md) have run real tasks with LiteLLM. The browser build uses sample data. The Mac app supports [on-device English and Thai dictation](m2-speech.md) and sends the transcript automatically when you finish speaking.

Verified:

- The offline suite and the gate pass on macOS arm64: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`. No test touches the network unless `WAJA_LIVE=1`.
- A turn with several tool calls runs end to end and resumes, in an offline test (`a_turn_with_several_tool_calls_runs_end_to_end_and_resumes`).
- The `anthropic` and `gemini` providers pass their offline tests.
- Release build, macOS arm64: 5.9 MB binary, about 8.5 MB peak memory and about 6 ms per start for `waja help` (the first start after a build took 0.52 s).
- The gate passes on Linux aarch64 in a container with Rust 1.100.1 (see `docs/p1-results.md`). The desktop voice feature was tested on macOS arm64.

Open:

- `anthropic` and `gemini` are written from the official documentation and tested offline against it. They have not been run against the live API.
- Signing in with ChatGPT has run rooms with one real account and one model (`gpt-6-luna`). The other models of a plan have not been tried. The quota of OpenCode Go is written from the official documentation and tested offline, not with a real account. The quota of ChatGPT has been read once through a real Codex CLI.
- Work with Claude Code is tested offline with a program that stands for it, and by hand with the real Claude Code 2.1.358 against a pretended API on this computer. It has not been run with a real Claude account yet, so the numbers of that plan have not been seen from a real one either.
- Linux x86_64 has only been run in emulation (Rosetta on a Mac), and the whole gate has not passed there in one run: 1051 tests passed and 22 failed. Of these, 21 pass when nothing else runs beside them, and one showed a fault that is fixed now.
- The gate of `ui/` has not passed on Linux in one run. On aarch64 the 17 tests that failed pass since the fixes and with the packages they need. On x86_64 it has not been run. See `docs/p1-results.md`.
