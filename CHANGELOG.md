# Changelog

All notable changes to Bark Torrent will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **M1 Engine + CLI**:
  - `librqbit` v9.1.0 capability spike documented in `docs/m1_engine_spike.md`.
  - `bark-core`: `Engine` trait, `LibrqbitEngine`, `FakeEngine`, `Session` actor (`mpsc` + `watch` + `broadcast`), SQLite state persistence (`bark.db` WAL + migrations + corrupt DB recovery), `config.toml` loader/validator with `toml_edit` comment-preserving updates and env overrides, `AppPaths` (`BARK_HOME` + XDG), rate/duration/byte unit helpers, and `SEC-01`/`SEC-02`/`SEC-05` path sanitization.
  - `bark-daemon`: JSON-RPC 2.0 Unix socket server (`0700`/`0600`, `peer_cred` UID check), `IpcClient`, advisory `bark.pid` lock, live config reload watcher, graceful shutdown, and systemd/launchd service installer.
  - `bark-cli`: `add` (magnet/file/URL/stdin, `--wait`), `list`, `info`, `pause`, `resume`, `remove`, `recheck`, `move`, `files`, `queue`, `label`, `trackers`, `limit`, `stats`, `config`, `daemon`, `completions`, `doctor`, `backup`/`restore`, `--embedded`, `--no-autostart`, `--json` outputs (`docs/schemas/`), and CLI E2E tests.
- **M0 Setup**:
  - Initial Cargo workspace (`bark-proto`, `bark-core`, `bark-daemon`, `bark-webui`, `bark-cli`).
  - Dual licensing (`MIT OR Apache-2.0`), `rust-toolchain.toml`, and `deny.toml`.
  - Branding assets (`assets/branding/`) including SVG icon, SVG logo, ASCII dog, and colour palette.
  - GitHub Actions CI workflow, Dependabot config, and issue/PR templates.
