<p align="center">
  <img src="assets/branding/bark_torrent_logo.svg" alt="Bark Torrent" width="520">
</p>

<p align="center">
  <strong>A lightweight, free, open-source BitTorrent client.</strong><br>
  No ads. No telemetry. Terminal-first CLI &amp; TUI, shared Rust core.
</p>

---

## Overview

**Bark Torrent** is a fast, lightweight BitTorrent client built in Rust around a single shared `bark-core` library. It ships first as a single `bark` binary combining a scriptable CLI, an interactive terminal UI, and a background daemon, with a remote Web UI and desktop/mobile apps on the roadmap.

> **Legal Notice:** BitTorrent is a legitimate, general-purpose file-transfer protocol. Use Bark Torrent only for content you have the right to download or distribute (such as Linux ISOs, open media, and public-domain works).

## Architecture

- **`bark-core`**: UI-free Rust core (engine abstraction, session management, config, persistence, scheduling, RSS, streaming, filtering).
- **`bark-proto`**: Shared wire types for local JSON-RPC IPC and REST API.
- **`bark-daemon`**: Background daemon owning the session and IPC server.
- **`bark-webui`**: Optional remote Web UI and REST/WebSocket API.
- **`bark-cli`**: Single `bark` binary providing scriptable CLI commands and the interactive TUI.

See [bark_torrent_spec.md](bark_torrent_spec.md) for the full product and technical specification.

## Quick Start (Development)

```bash
cargo build --locked
cargo run --bin bark -- --version
cargo run --bin bark -- --version --json
cargo test --workspace
```

## Roadmap

- **M0 (Setup)**: Workspace, branding, docs, and CI *(current)*
- **M1 (Engine + CLI)**: `librqbit` spike, core session, daemon/IPC, SQLite persistence, CLI commands
- **M2 (TUI)**: `ratatui` interactive dashboard, slash commands, history, tab completion
- **M3 (Premium)**: Streaming, scheduler, RSS rules, IP filter, VPN/proxy bind, Web UI
- **M4–M6**: Tauri 2 desktop GUI, Android, iOS
- **M7**: Polish, localization, packaging, v1.0.0 release

## License

Dual-licensed under either of:

- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

at your option.
