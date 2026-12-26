# Waja agent notes

## Gate (must pass before every commit)

```bash
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

The screens live in `ui/`, a workspace of its own with its own `Cargo.lock`. Its gate, before every commit that touches `ui/`:

```bash
cargo build -p waja-cli && cd ui && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo check -p waja-web --target wasm32-unknown-unknown
```

## Global constraints

- Toolchain `1.100.1`, edition `2024`, resolver `3`.
- Platforms: macOS arm64, Linux x86_64 and aarch64. No Windows.
- Shipped direct dependencies only from `deps-allow.txt`: `tokio`, `reqwest` (rustls, no default features), `serde`, `serde_json` (`preserve_order`), `rustix`, `libc`, `futures-util`, `unicode-width`, `regex-lite`, `sha2`, `getrandom`. Anything else needs the user's approval.
- `libc` only for `localtime_r` in `util::time`.
- `unsafe` only in `crates/util/src/time.rs` and `crates/pty`, each block with a `// SAFETY:` comment.
- POSIX calls (flock, exec, isatty, signal, PTY) live in `util` and `pty` only.
- No `print!`, `println!`, `eprint!`, `eprintln!`, `dbg!` in shipped code. Output goes through `core::ui`.
- No process-level state in library crates: home, cwd, environment, input and output belong to `App`. No `std::env`, `set_current_dir` or `std::process::exit` outside `crates/cli`.
- Never hold a `RefCell` borrow across `.await` or across any hook point call.
- Names: binary `waja`, crates `waja-<folder>`, home `~/.waja` or `WAJA_HOME`, project folder `.waja`, env vars `WAJA_*`, `User-Agent: waja/<version>`.
- Hook point names stay exactly as in a0lite.
- The messages of a front end change in `protocol/waja.schema.json` first, and in version 2 they only get additions.
- `crates/protocol` may depend only on `serde` and `serde_json` (today `serde_json` alone) and must build for `wasm32-unknown-unknown` (`cargo build -p waja-protocol --target wasm32-unknown-unknown`).
- All tests run offline with a temporary home. Live tests run only when `WAJA_LIVE=1`.
- MIT license; keep the Agent Zero, s.r.o copyright line in `LICENSE`.
- The key of the keeper is in the Keychain and on the stdin of `waja --keeper-link` and `waja --keeper` only: never in a file, an argument, the environment or a log. `waja --rooms` gets no key and opens no socket.
- Keys and tokens of apps are in `mcp-auth/` of the home and come on stdin only: never in `config.json`, an argument, the environment, an error or a log.
- Do not present Waja as Agent Zero: no `a0` preset, no `HTTP-Referer`, `X-Title` or `X-OpenRouter-Categories` headers.
- A change under assets/ raises the workspace version (pinned by a test): an installed home keeps its assets per version.
- `ui/`: shipped direct dependencies only from `ui/deps-allow.txt`. Anything else needs the user's approval.
- `ui/`: `waja-app` does not touch the system: no `std::process`, `std::thread`, `std::fs`, `std::env`, `std::net`, `std::time`, no `target_os`. The programs in `ui/apps/` do that.
- `ui/`: moving the Rune revision is a commit of its own, with pictures of the screens in `ui/shots/` for the user to look at first.
- One commit per task, after the gate passes. Never push.
