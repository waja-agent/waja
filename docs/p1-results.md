# P1 results

First measured on 2026-12-18. Live checks updated on 2026-12-20.

## Confirmed

These are covered by offline tests that run on every `cargo test --workspace`.

- Fields of a reply that a provider lists in `keep` (for `litellm`: `thinking_blocks`) are collected from the stream deltas and stored on the assistant message under `_extras["llm.keep"]`, together with the name of the provider.
- Pieces that arrive as arrays are joined in order. Neighbouring `thinking` blocks become one block: their text is joined and the last signature that is not empty is used. Blocks of another kind stay whole.
- The kept fields go back as top-level keys of that assistant message, only to the provider that sent them, and only for fields the provider still lists in `keep`.
- When a request that carried kept fields is refused with a 400, the fields are removed from the conversation and the request is sent once more. This happens at most once per call. A 400 without kept fields in the request is final.
- With `cache` set to `cache_control`, the system message and the last message go out with a `cache_control: {"type": "ephemeral"}` marker on their last content block. The stored conversation is not changed.
- The cache counts the provider reports (`prompt_tokens_details.cached_tokens`, `cache_creation_input_tokens`) stay in the usage.
- A provider prints without its key and without the values of its headers.
- The status and the retry-after of an earlier request do not survive into a request that a `FETCH` hook answers.

## Live checks on 2026-12-20

The configured LiteLLM proxy returned a call to `shout` in one request. The streaming deltas contained `role`, `content` and `tool_calls`. The arguments arrived in pieces and replay as `{"text":"hi"}`. The recording in `crates/ext/tests/cassettes/litellm_tool_call.json` uses a local address, a placeholder model, synthetic IDs and timestamp, and only content-type headers. The offline replay now requires this file. No `thinking_blocks` arrived in this run. Their joining rules still have only fixture coverage.

In a temporary home the island requested approval before writing the date to `hello.txt` and reading it back. The file and answer both contained `2026-12-20`. The same chat opened in a PTY with its prior messages. Asked which file it had created, the model recalled `hello.txt`. Ctrl+C during `sleep 30` displayed `Interrupted` and returned the prompt. The command `/exit` printed a resume command for the same ID. See [M1 results](m1-results.md) for the split between automated and native checks.

## Measurements (Task 25)

Machine: Apple M4, macOS 27.2.1 (build 26B131), `uname -m` = `arm64`. Toolchain: `rustc 1.100.1 (20ddd0171 2026-11-25)`; measured again on 2026-12-18, after the pin was raised from 1.98.0 (with 1.98.0: 5,862,352 bytes, 8,486,912 bytes, 0.42 s and 6.7 ms). Release profile: `lto = "thin"`, `codegen-units = 1`, `strip = true`, `panic` at its default (`unwind`, because `App::register` catches the panic of a plugin).

The built program never ran with the inherited environment: every run used `env -i` and a temporary home.

```bash
cargo build --release -p waja-cli
B="$(mktemp -d)"
ls -l target/release/waja
/usr/bin/time -l env -i PATH=/usr/bin:/bin HOME="$B/home" WAJA_HOME="$B/waja" ./target/release/waja help < /dev/null > /dev/null
time (for i in $(seq 20); do env -i PATH=/usr/bin:/bin HOME="$B/home" WAJA_HOME="$B/waja" ./target/release/waja help < /dev/null > /dev/null; done)
rm -rf "$B"
```

`waja help` prints the list of commands and ends, so it is a fair measure of a start.

| What | Result |
| --- | --- |
| Binary size | 5,879,568 bytes |
| Maximum resident set size | 8,503,296 bytes (two more first starts: 8,503,296 and 8,486,912 bytes) |
| First start (empty `WAJA_HOME`: the assets are written) | 0.52 s the very first run after the build (cold binary on macOS). Two more first starts with an empty home: 0.01 s each (the resolution of `time -l`) |
| 20 later starts | 0.116 s in all, mean 5.8 ms per start (a second round of 20: 0.105 s) |

## Linux aarch64 (Task 25)

Run in a container (linux/arm64) with the repository mounted read-only, the build in `/tmp/target` inside the container, a user that is not root, no variable of the host. Image `rust:1.98` (551 MB, `docker pull --platform linux/arm64 rust:1.98`); the toolchain 1.100.1 of `rust-toolchain.toml` was installed by rustup in the container. Run again on 2026-12-18, after the pin was raised from 1.98.0.

```bash
docker run --rm --platform linux/arm64 --user 1000:1000 \
  -v "$PWD":/w:ro -w /w \
  -e HOME=/tmp/home -e CARGO_TARGET_DIR=/tmp/target \
  rust:1.98 sh -c 'mkdir -p /tmp/home && uname -m && rustc --version && cargo test --workspace --locked 2>&1 | grep -E "Running|Doc-tests|test result|FAILED|failed|panicked|error"'
```

Result: `uname -m` = `aarch64`, `rustc 1.100.1 (20ddd0171 2026-11-25)`. No test failed. Same counts as on macOS:

| Crate | Unit tests | Tests in `tests/all` |
| --- | --- | --- |
| `waja-ai` | 3 passed | 86 passed |
| `waja-ai-replay` | 0 | 12 passed |
| `waja-cli` | 2 passed | 20 passed |
| `waja-core` | 1 passed | 69 passed |
| `waja-ext` | 0 | 246 passed |
| `waja-plugins` | 0 | 42 passed |
| `waja-pty` | 0 | 18 passed (real bash in a PTY) |
| `waja-util` | 2 passed | 22 passed |

Doc tests: 0 in every crate. 523 tests in all. Linux x86_64: not run.

### Run again on 2026-12-22

The whole gate, with the image of the pinned toolchain, `rust:1.100.1` (560 MB), so rustup installs only `rustfmt` and `clippy`. `--init` is needed: without a process that collects ended programs they stay as zombies, and the tests that wait for a program to end fail.

```bash
docker run --rm --init --platform linux/arm64 --user 1000:1000 \
  -v "$PWD":/w:ro -w /w \
  -e HOME=/tmp/home -e CARGO_TARGET_DIR=/tmp/target \
  rust:1.100.1 sh -c 'mkdir -p /tmp/home && cargo fmt --check && cargo clippy --workspace --all-targets --locked -- -D warnings && cargo test --workspace --locked'
```

Result: 1073 passed, 0 failed, 3 ignored (they need `WAJA_LIVE=1`), the same as on macOS arm64. The run found two faults that only show on Linux, both fixed: saved shells hung on Debian and Ubuntu, and disk checks with GNU `find` and `du` named omissions and sizes that were not real. This was the tree of `617afe9`.

### Linux x86_64, 2026-12-22

The same image for `linux/amd64`, in Docker Desktop on an Apple M4 with 2 processors for the machine of Docker. Rosetta translates the programs, so this is no real x86_64 computer. Another container was building at the same time.

`cargo fmt --check`, `cargo clippy` and the build pass. The tests: 1051 passed, 22 failed, 3 ignored.

- 21 of the 22 were too slow and not wrong: 20 tests of JavaScript in Code Mode, which has 2 seconds for each stretch, and `gate::a_long_text_is_judged_in_no_time`, which has 5 seconds and took 8.8. With no other work in Docker all 21 passed, twice in a row.
- `shell::an_interrupt_reaches_a_shell_inside_the_shell` showed a real fault, on aarch64 too: on a busy machine a Ctrl+C for a shell inside the shell could leave the outer one in front, and the next command went to the wrong shell. Fixed in `42d18e7`. The test failed in 8 of 9 runs on aarch64 before that, and in none of 27 after it (18 on aarch64, 9 on x86_64).

### Both Linux systems, 2026-12-25

The whole gate with the same image, on aarch64 and on x86_64 (under Rosetta, as above), on the commit that adds these lines: 1185 passed, 0 failed, 3 ignored on each. macOS arm64: 1186 passed. The tests that were too slow on x86_64 before pass there now.

The tests of Ctrl+C were also repeated beside 6 programs that keep the 2 processors busy: 105 passed on aarch64 and 84 on x86_64, none failed.

To compare two versions in one container, give each a `CARGO_TARGET_DIR` of its own. Cargo goes by the time a file was changed, so the second one is otherwise taken from the build of the first.

### The `ui/` workspace on Linux aarch64, 2026-12-22

`cargo fmt --check`, `cargo clippy`, the build and `cargo check -p waja-web --target wasm32-unknown-unknown` pass. The tests: 731 passed, 17 failed, 2 ignored.

- 15 tests of `life::` and `overlay::` found no graphics adapter. They pass with Mesa, which draws with the processor. The tests of `path::`, `real::`, `life::` and `overlay::`, 60 in all, then took 26 minutes.
- `parts::letters_that_take_no_room_do_not_pile_up_either` showed a real fault: Linux draws the same box for each letter that no font has, so commands with different letters looked the same. Fixed in `6ae73f9`.
- `real::a_thai_name_of_a_file_is_not_lost` showed another one: programs got `en_US.UTF-8`, which many Linux systems do not have. Fixed in `69da58e`.

The groups with these tests pass since then. The whole suite has not been repeated, and the gate of `ui/` has not been run on Linux x86_64.

On macOS the gate of `ui/` passed (748 passed, 0 failed, 2 ignored) with an earlier form of the fix in `6ae73f9`. With the final form it was stopped before its end, at 464 passed and 1 failed: `window::an_answer_that_is_nested_for_ever_stops_nothing`, which limits the time of a layout, on a machine with a load of 80 to 100. Run alone on `cf11bf7` with a load of 3.5 it passes (once, 6.25 s for the whole test), so the load was probably the reason; the message of the failure was not kept. The whole gate has not been repeated.

What `ui/` needs in the image `rust:1.100.1`:

- To build: `libasound2-dev cmake clang lld`. On aarch64 GNU `ld` needed more than 15 minutes and 3 GB for one link of `waja-web`; with `lld` in its place all links took 64 seconds. On x86_64 Rust uses `lld` by itself. With 4 GB of memory, link one at a time (`CARGO_BUILD_JOBS=1`).
- To run the tests: `libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libfontconfig1 libfreetype6 fontconfig`, for graphics `mesa-vulkan-drivers libvulkan1`, and for the letters `fonts-noto-core fonts-noto-cjk fonts-noto-color-emoji`. Without a CJK font two tests of `parts::` fail.
- A copy of the repository that can be written to, with `cargo build -p waja-cli` done in it: the tests look for `target/debug/waja` there.

## Criteria of "P1 is done" (spec section 8)

1. **A turn with several tool calls runs end to end offline: met.** `a_turn_with_several_tool_calls_runs_end_to_end_and_resumes` (`crates/cli/tests/all/e2e.rs`) passes.
2. **An interactive session does one real task with the user's LiteLLM proxy and the chat resumes: met.** See the December 20 checks above.
3. **The `anthropic` and `gemini` protocols pass their offline tests: met offline.** `crates/ai/tests/all/anthropic.rs` (24 tests), `crates/ai/tests/all/gemini.rs` (35), `crates/plugins/tests/all/anthropic.rs` (16), `crates/plugins/tests/all/gemini.rs` (12) all pass. These tests use scripted SSE bodies, not recorded cassettes. Only LiteLLM has a recorded cassette. No call to the live API of Anthropic or Gemini has been made.
4. **The gate passes: met.** `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` passes on macOS arm64: 523 tests, 0 failed.

All four checks have passed on macOS arm64. The test counts above describe the original P1 run.

## Measurements for a front end (M1a, Task 8)

Dated 2026-12-19. Machine: Apple M4, macOS 27.2.1, `arm64`. Toolchain: `rustc 1.100.1 (20ddd0171 2026-11-25)`. Same release profile as above. The binary was built from the commit that adds these tests.

Every run used an empty environment (`PATH`, `HOME` and `WAJA_HOME` only) and a temporary home that was not the home of any user. The time is read by a small loop (Python 3, `subprocess`): it starts the process with pipes, reads the first line of stdout, notes the time, closes stdin and waits for the exit code 0. Each figure is the median of 40 runs, after one run that is not counted. The loop is run twice; both rounds are given. The time includes starting the process from Python, which is the same for every row.

```bash
cargo build --release -p waja-cli
ls -l target/release/waja
# per run: waja --isolated pipe 2    (time to the line {"session":...})
#          waja help                 (time of the whole process, as in the table above)
```

| What | Result | The figure it stands beside |
| --- | --- | --- |
| Binary size | 6,198,192 bytes | 5,879,568 bytes in the table above: 318,624 bytes more (+5.4%) (the code added since that table was measured) |
| `pipe 2` from start to `session`, home that has run before | median 23.3 ms and 22.5 ms (smallest 19.4 ms, largest 29.5 ms) | no earlier figure: `pipe 2` did not exist |
| `pipe 2` from start to `session`, empty home each run | median 23.1 ms and 23.9 ms | no earlier figure |
| `waja help`, whole process, same loop | median 4.8 ms and 4.4 ms | mean 5.8 ms per start in the table above (another loop, so the two are close but not the same measure) |

`pipe 2` takes about 18 ms more than `waja help` before it says `session`. It has not been looked into where that time goes. The peak memory of `pipe 2` was not measured.
