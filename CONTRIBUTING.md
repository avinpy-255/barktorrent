# Contributing to Bark Torrent

Thank you for your interest in contributing to Bark Torrent!

## Development Setup

1. Install the Rust toolchain (`rustup` will read `rust-toolchain.toml`).
2. Build and test the workspace:

```bash
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## Architecture Guidelines

- `bark-core` MUST NOT depend on any UI crate (`clap`, `ratatui`, `crossterm`, `axum`, `tauri`, etc.).
- Public items in `bark-core` and `bark-proto` MUST have doc comments (`#![deny(missing_docs)]`).
- `unsafe` code is forbidden across Bark crates (`#![forbid(unsafe_code)]`) except in explicitly reviewed platform modules.
- Every bug fix should include a regression test.
- Follow [Conventional Commits](https://www.conventionalcommits.org/) (`feat:`, `fix:`, `chore:`, `docs:`, `test:`).

## Code of Conduct

All contributors are expected to abide by our [Code of Conduct](CODE_OF_CONDUCT.md).

## Licensing (Inbound = Outbound)

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Bark Torrent by you, as defined in the Apache-2.0 license, shall be dual-licensed under `MIT OR Apache-2.0`, without any additional terms or conditions.
