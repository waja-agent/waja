# Waja

Waja is a terminal coding agent written in Rust. It is a port of the a0lite agent: a small kernel with hook points, and every feature built as an extension on top of it.

## Status

P1 (kernel) is under construction. Nothing is released yet.

## Build and test

```bash
cargo build --workspace
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

Toolchain is pinned to Rust 1.98.0 by `rust-toolchain.toml`.
