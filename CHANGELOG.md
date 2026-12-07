# Changelog

All notable changes to Bark Torrent will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- **M2 Interactive TUI**:
  - `bark` now launches the full-screen `ratatui` + `crossterm` interactive TUI when stdout is a TTY (with `--splash` and `tui.splash_on_first_run` displaying the centred 47×88 ASCII dog banner).
  - Live Snapshot + incremental `Event` sync (`TorrentAdded`, `TorrentRemoved`, `TorrentStateChanged`, `TorrentProgress`, `TorrentMetadataReady`, `TorrentCompleted`, `TorrentError`, `SessionStats`, `AltSpeedChanged`, `Notice`, `DaemonShuttingDown`) with automatic daemon reconnect backoff (`0.5s`–`5s`).
  - Responsive layout breakpoints (`>=120`, `80–119`, `60–79`, `<60×15` compact mode), collapsible 5-row dog banner (`Ctrl+B`), virtualized table rendering (`NFR-07`), multi-select (`Space`), sort (`s`/`S`), filter popup (`f`) and live name filter (`/filter`, `Ctrl+F`), and 80ms braille spinners.
  - Details panel (`Enter`/`Esc`, right split at `>=140` cols or bottom 50%) with Files, Peers, Trackers, and Info tabs (`1`–`4`, `Tab`/`Shift+Tab`), clipboard copy (OSC 52 + `arboard`), and OS file/folder opener (`o`, `FR-FILE-05`).
  - Claude Code-style `tui-textarea` prompt with Appendix C tokenizer, all M2 slash commands (`/add`, `/list`, `/info`, `/pause`, `/resume`, `/remove`, `/recheck`, `/move`, `/rename`, `/trackers`, `/limit`, `/filter`, `/label`, `/config`, `/webui`, `/theme`, `/help`, `/quit [--stop]`), Tab completion popup, inline hints, Emacs bindings, `Ctrl+R` reverse search, multi-line paste confirmation, and persistent deduplicated prompt history.
  - Themes (`bark`, `bark-light`, `mono`, custom TOML) across truecolor, 256-colour, 16-colour, and monochrome (`NO_COLOR`), custom `[tui.keys]`, `tui.mouse`, RAII `TerminalGuard` + panic restoration hook, `FR-LIFE-09` (`bark rename`), `FR-LIFE-10` SQLite tracker overrides, and `TestBackend` + `insta` snapshot tests.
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
