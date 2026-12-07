# Bark Torrent: Product and Technical Specification

| Field | Value |
|---|---|
| Document | Bark Torrent Specification |
| Version | 1.0 (draft) |
| Date | 2026-12-07 |
| Source | `bark_torrent_project_plan.md` (v2) |
| Status | Draft for implementation |
| License of the project | `MIT OR Apache-2.0` |

This document turns the Bark Torrent project plan into a buildable, testable specification for a production-ready v1.0. Where the plan states a goal, this spec states the requirement, the interface and the acceptance test.

---

## Table of Contents

1. [Overview](#1-overview)
2. [Users and Use Cases](#2-users-and-use-cases)
3. [Functional Requirements](#3-functional-requirements)
4. [Non-Functional Requirements](#4-non-functional-requirements)
5. [Architecture](#5-architecture)
6. [Core API](#6-core-api)
7. [Event Model](#7-event-model)
8. [Local IPC Protocol](#8-local-ipc-protocol)
9. [Remote Web UI and REST API](#9-remote-web-ui-and-rest-api)
10. [Data Model and Persistence](#10-data-model-and-persistence)
11. [Configuration](#11-configuration)
12. [CLI Specification](#12-cli-specification)
13. [TUI Specification](#13-tui-specification)
14. [Premium Features](#14-premium-features)
15. [Desktop GUI (Tauri 2)](#15-desktop-gui-tauri-2)
16. [Android](#16-android)
17. [iOS](#17-ios)
18. [Security](#18-security)
19. [Privacy](#19-privacy)
20. [Logging and Diagnostics](#20-logging-and-diagnostics)
21. [Testing Strategy and CI](#21-testing-strategy-and-ci)
22. [Packaging, Release and Updates](#22-packaging-release-and-updates)
23. [Documentation, Localization and Community](#23-documentation-localization-and-community)
24. [Milestones and Exit Criteria](#24-milestones-and-exit-criteria)
25. [Risks and Open Questions](#25-risks-and-open-questions)
- [Appendix A: Palette and Theme Tokens](#appendix-a-palette-and-theme-tokens)
- [Appendix B: Banner and Splash](#appendix-b-banner-and-splash)
- [Appendix C: Slash Command Grammar](#appendix-c-slash-command-grammar)
- [Appendix D: JSON Output Schemas](#appendix-d-json-output-schemas)
- [Appendix E: Traceability to the Project Plan](#appendix-e-traceability-to-the-project-plan)

---

## 1. Overview

### 1.1 Purpose

Bark Torrent is a lightweight, free, open-source BitTorrent client. It ships first as a single `bark` binary with a scriptable CLI and an interactive, Claude Code-style TUI. Later it gains a Tauri 2 desktop app and Android/iOS apps. Every interface shares one Rust core. It offers, at no cost and with no ads or telemetry, the features other clients put in premium tiers: streaming, scheduling, RSS automation, remote control, IP filtering and VPN binding.

### 1.2 Scope of v1.0

In scope:

- The `bark` binary (CLI and TUI) on Linux, macOS and Windows.
- A background daemon that owns the torrent session.
- Premium features: streaming, scheduler, RSS, IP filter, proxy and interface binding, remote web UI, torrent creation.
- The desktop GUI on Windows, macOS and Linux.
- An Android app.
- An iOS build distributed outside the App Store if needed (best effort).

Out of scope (v1.0):

- Implementing the BitTorrent protocol from scratch.
- A built-in torrent search engine or index.
- Cloud storage, accounts or paid sync.
- A built-in file converter and antivirus engine. Only a hook to an external scanner is provided (see FR-INT-05).

### 1.3 Conventions

- **MUST**, **SHOULD**, **MAY** follow RFC 2119.
- Requirement IDs:
  - `FR-<AREA>-<n>`: functional requirement.
  - `NFR-<n>`: non-functional requirement.
  - `SEC-<n>`: security requirement.
  - `PRV-<n>`: privacy requirement.
- Priorities: **Must** (blocks the release), **Should** (expected in v1.0), **Could** (nice to have).
- Phase numbers match the project plan: 1 CLI, 2 TUI, 3 Premium, 4 Desktop, 5 Android, 6 iOS.
- Statements about librqbit marked **[VERIFY-M1]** are assumptions. They MUST be confirmed during the M1 engine spike (section 5.6).

### 1.4 Glossary

| Term | Meaning |
|---|---|
| Core | The `bark-core` crate: all torrent logic, no UI. |
| Daemon | The long-lived `bark daemon` process that owns the session. |
| Client | Any interface talking to the daemon: CLI, TUI, web UI, GUI. |
| Session | The set of torrents managed by one daemon, with shared limits and settings. |
| Info hash | The SHA-1 (v1) or SHA-256 (v2) identifier of a torrent. |
| Torrent ID | The short numeric ID shown to users (see 10.2). |
| Engine | librqbit, wrapped by the core. |
| Alt speed | An alternative pair of speed limits that the scheduler can switch on. |

---

## 2. Users and Use Cases

### 2.1 Personas

| Persona | Description | Primary interface |
|---|---|---|
| Terminal power user | A developer who lives in the terminal and wants a fast keyboard-driven client. | TUI, CLI |
| Home server / seedbox user | Runs Bark headless on a NAS or VPS and controls it remotely. | Daemon, web UI, CLI over SSH |
| Desktop user | Wants a normal app with tray icon and double-click `.torrent` handling. | Desktop GUI |
| Mobile user | Downloads Linux ISOs or open media on a phone. | Android app |
| Scripter / automator | Uses `bark` in shell scripts, cron jobs and CI. | CLI with `--json` |

### 2.2 Key user journeys

| ID | Journey | Steps | Success |
|---|---|---|---|
| UJ-1 | First run | Install, run `bark`, see the splash, confirm the download folder, paste a magnet. | The torrent downloads with no config editing. |
| UJ-2 | Scripted download | `bark add <magnet> --wait --json` in a script. | Exit code 0 when complete; JSON describes the result. |
| UJ-3 | Daily TUI use | Open `bark`, watch progress, pause one torrent, view peers, quit. Downloads continue in the background. | No torrent stops when the TUI closes. |
| UJ-4 | Stream a video | `/stream 3` in the TUI. | The video plays in the system player within 10 s on a healthy swarm. |
| UJ-5 | Night-time full speed | Set a schedule: limited 08:00–23:00, unlimited at night. | Limits switch automatically, including across DST changes. |
| UJ-6 | RSS automation | Add a feed and a regex rule for new episodes. | Matching items are added once each; duplicates are skipped. |
| UJ-7 | Remote control | Enable the web UI, set a password, open it from a phone browser on the LAN. | Full control with authentication over HTTPS. |
| UJ-8 | VPN safety | Bind to `wg0` with the kill switch on, then the VPN drops. | All peer traffic stops until `wg0` is back. |

---

## 3. Functional Requirements

Each requirement lists priority, phase and acceptance criteria (AC).

### 3.1 Torrent intake (FR-ADD)

| ID | Requirement | Priority | Phase | Acceptance criteria |
|---|---|---|---|---|
| FR-ADD-01 | Add a torrent from a magnet URI (BEP 9). Metadata is fetched from peers/DHT. | Must | 1 | Adding a valid magnet shows state `fetching-metadata`, then `downloading`. |
| FR-ADD-02 | Add from a local `.torrent` file. | Must | 1 | Torrent appears with correct name, size and file list. |
| FR-ADD-03 | Add from an HTTP(S) URL pointing to a `.torrent` file (max 10 MiB, 30 s timeout). | Should | 1 | Valid URL adds; non-torrent content returns error `invalid-torrent`. |
| FR-ADD-04 | Add from stdin (`bark add -`). | Should | 1 | `cat x.torrent \| bark add -` adds it. |
| FR-ADD-05 | Detect duplicates by info hash. Adding a duplicate merges new trackers into the existing torrent and does not create a second entry. | Must | 1 | Second add returns the existing ID with `duplicate: true`. |
| FR-ADD-06 | Options at add time: save path, paused, file selection, sequential, label, per-torrent limits, skip hash check. | Must | 1 | Each option is reflected in `bark info`. |
| FR-ADD-07 | Watch folder: `.torrent` files dropped into a configured folder are added, then moved to `<watch>/added/` (or deleted, if configured). | Should | 3 | A file dropped in the folder is added within 5 s. |
| FR-ADD-08 | Support BitTorrent v1 and, if the engine supports it, v2/hybrid torrents. **[VERIFY-M1]** | Should | 1 | v1 is required; v2 support is documented either way. |

### 3.2 Torrent lifecycle (FR-LIFE)

| ID | Requirement | Priority | Phase | Acceptance criteria |
|---|---|---|---|---|
| FR-LIFE-01 | Pause and resume one torrent, a list of torrents, or all torrents. | Must | 1 | State changes within 1 s; peer connections close on pause. |
| FR-LIFE-02 | Remove a torrent, optionally deleting its data. Deleting data requires confirmation in interactive modes. | Must | 1 | Without `--delete-files` the data stays; with it the files and empty directories created by Bark are removed. |
| FR-LIFE-03 | Seeding continues after completion until a seeding goal is reached (FR-LIFE-07) or the user stops it. | Must | 1 | Completed torrents show `seeding` and upload to peers. |
| FR-LIFE-04 | Force recheck: re-verify pieces on disk. | Must | 1 | Corrupted pieces are found and re-downloaded. |
| FR-LIFE-05 | Move storage: move data to a new path while the torrent stays in the session. | Should | 1 | Files move; the torrent resumes from the new path without rechecking. |
| FR-LIFE-06 | Queueing: limits on active downloads (default 5), active seeds (default 5) and total active torrents (default 10). Extra torrents wait in `queued`. Queue position can be moved up, down, top or bottom. | Must | 1 | With a limit of 2, the third torrent shows `queued` until a slot frees. |
| FR-LIFE-07 | Seeding goals: stop or remove after a ratio (default off) or a seeding time (default off), globally or per torrent. | Should | 1 | The torrent stops at the configured ratio, within 1%. |
| FR-LIFE-08 | All torrents and their states survive daemon restart, crash and reboot. | Must | 1 | `kill -9` on the daemon, then restart: all torrents return to their previous state without a full recheck. |
| FR-LIFE-09 | Rename torrent display name (not files on disk). | Could | 2 | The new name shows in all clients. |
| FR-LIFE-10 | Add or remove trackers on a torrent. | Should | 2 | Changes show on the trackers tab and are used for the next announce. |
| FR-LIFE-11 | Disk-full handling: the torrent goes to state `error` with reason `disk-full`, and the user is told. Other torrents are not affected. | Must | 1 | A full test partition produces a clear error. Resume works after freeing space. |

### 3.3 Files (FR-FILE)

| ID | Requirement | Priority | Phase | Acceptance criteria |
|---|---|---|---|---|
| FR-FILE-01 | List the files in a torrent with size, progress and priority. | Must | 1 | `bark info <id> --files` shows all files. |
| FR-FILE-02 | Select or deselect files to download, at add time and later. | Must | 1 | Deselected files are not written beyond pieces they share with selected files. |
| FR-FILE-03 | File priority: skip, low, normal, high. **[VERIFY-M1]** If the engine supports only on/off, priority degrades to selection plus piece ordering in the core. | Should | 1 | High-priority files finish first on a healthy swarm. |
| FR-FILE-04 | Optional `.part` suffix on incomplete files. | Could | 3 | Files are renamed when complete. |
| FR-FILE-05 | Open file and open containing folder (GUI and TUI on a local session). | Should | 2 | Uses the OS default handler. |

### 3.4 Bandwidth and connections (FR-LIM)

| ID | Requirement | Priority | Phase | Acceptance criteria |
|---|---|---|---|---|
| FR-LIM-01 | Global download and upload rate limits (0 = unlimited). | Must | 1 | Measured average over 30 s is within 10% of the limit. |
| FR-LIM-02 | Per-torrent download and upload limits. **[VERIFY-M1]** | Must | 1 | Same tolerance per torrent. |
| FR-LIM-03 | Global and per-torrent connection limits; maximum half-open connections. | Must | 1 | The peer count never exceeds the limit. |
| FR-LIM-04 | Alt speed limits, toggled manually or by the scheduler. | Should | 3 | Toggle takes effect within 2 s. |
| FR-LIM-05 | Limits accept human units: `500K`, `2.5M`, `1G`, `unlimited` (IEC bytes per second; `KB/s` is also accepted). | Must | 1 | Parsing table tests pass. |

### 3.5 Network and protocol (FR-NET)

All of these are provided by the engine. The core configures and exposes them.

| ID | Requirement | Priority | Phase | Acceptance criteria |
|---|---|---|---|---|
| FR-NET-01 | DHT (BEP 5), on by default, can be turned off. | Must | 1 | Magnets with no trackers still resolve. |
| FR-NET-02 | Peer exchange (BEP 11). **[VERIFY-M1]** | Must | 1 | Peers learned through PEX show source `pex`. |
| FR-NET-03 | HTTP(S) and UDP trackers (BEP 15). | Must | 1 | Both types announce successfully. |
| FR-NET-04 | Local service discovery (BEP 14). **[VERIFY-M1]** | Could | 3 | Peers on the LAN are found. |
| FR-NET-05 | Protocol encryption (MSE/PE) with modes `prefer`, `require`, `disable`. **[VERIFY-M1]** This may be missing from librqbit; see 5.6. | Must | 1 | `require` refuses plaintext peers. |
| FR-NET-06 | uTP (BEP 29). **[VERIFY-M1]** | Should | 1 | Peers over uTP show transport `utp`. |
| FR-NET-07 | Listening port: fixed or random within a range, plus UPnP/NAT-PMP port mapping (on by default, can be turned off). | Must | 1 | Port is reachable from outside when the router supports UPnP. |
| FR-NET-08 | IPv4 and IPv6. | Must | 1 | Peers of both families connect. |
| FR-NET-09 | Private torrent flag (BEP 27) is honoured: no DHT, PEX or LSD for private torrents. | Must | 1 | No DHT traffic for a private torrent. |

### 3.6 Organization (FR-ORG)

| ID | Requirement | Priority | Phase | Acceptance criteria |
|---|---|---|---|---|
| FR-ORG-01 | Labels: zero or more free-form labels per torrent. | Should | 2 | `bark list --label linux` filters. |
| FR-ORG-02 | Categories: one category per torrent, each with its own default save path. | Should | 3 | A torrent added with a category saves to that category's folder. |
| FR-ORG-03 | Filter and sort by state, name, label, size, progress, speed, ratio, added date. | Must | 2 | Works in the CLI (`--filter`, `--sort`) and the TUI. |
| FR-ORG-04 | Search the torrent list by name (substring, case-insensitive). | Must | 2 | Typing in the TUI filter narrows the list as you type. |

### 3.7 Notifications and integrations (FR-INT)

| ID | Requirement | Priority | Phase | Acceptance criteria |
|---|---|---|---|---|
| FR-INT-01 | Desktop notification on completion and on error (where the OS supports it). On by default in the GUI; opt-in in the daemon. | Should | 3 | A notification appears on completion. |
| FR-INT-02 | Run an external program on completion with placeholders: `%N` name, `%F` content path, `%D` save dir, `%I` info hash, `%L` labels. | Should | 3 | The command runs with arguments passed as an argv list, never through a shell. |
| FR-INT-03 | `magnet:` and `.torrent` OS association (desktop and mobile). | Must | 4 | Clicking a magnet link opens Bark and adds it. |
| FR-INT-04 | Shell completions for bash, zsh, fish and PowerShell. | Must | 1 | `bark completions zsh` prints a working script. |
| FR-INT-05 | Antivirus hook: run a configured scanner command on completed files. A non-zero exit puts the torrent in `error: scan-failed`. | Could | 4 | A fake scanner that fails marks the torrent. |

### 3.8 Premium-style features

Detailed in section 14. The IDs are listed here for traceability.

| ID | Feature | Priority | Phase |
|---|---|---|---|
| FR-STR-* | Sequential download and streaming | Should | 3 |
| FR-SCH-* | Bandwidth scheduler | Should | 3 |
| FR-RSS-* | RSS feeds and auto-download rules | Should | 3 |
| FR-IPF-* | IP filtering | Should | 3 |
| FR-PRX-* | Proxy and VPN interface binding | Should | 3 |
| FR-WEB-* | Remote web UI | Should | 3 |
| FR-MK-* | Torrent creation | Could | 3–4 |

---

## 4. Non-Functional Requirements

### 4.1 Performance

Reference machine: 4-core x86_64, 8 GB RAM, SSD, Linux. Each target is measured in CI or in a release benchmark job (section 21.5).

| ID | Requirement | Target |
|---|---|---|
| NFR-01 | Size of the release `bark` binary (stripped, LTO, one binary that includes the daemon, CLI and TUI) | ≤ 15 MB on Linux x86_64; ≤ 20 MB on every platform |
| NFR-02 | Idle daemon memory (RSS) with 100 paused torrents | ≤ 40 MB |
| NFR-03 | Daemon memory with 20 active downloads at 100 MB/s total | ≤ 250 MB, excluding OS page cache |
| NFR-04 | Daemon CPU when idle (no active transfers) | < 1% of one core averaged over 60 s |
| NFR-05 | Cold start of `bark list` against a running daemon | ≤ 100 ms (p95) |
| NFR-06 | Time from `bark` start to first TUI frame | ≤ 300 ms (p95), including starting the daemon if it is not running |
| NFR-07 | TUI redraw time with 5,000 torrents | ≤ 16 ms per frame (p99); scrolling stays smooth |
| NFR-08 | Throughput | Saturates a 1 Gbit/s link on a healthy swarm on the reference machine |
| NFR-09 | Daemon restart with 1,000 torrents | All torrents restored within 5 s, without a full recheck |
| NFR-10 | Event latency (engine change to client display) | ≤ 500 ms |

### 4.2 Reliability

| ID | Requirement |
|---|---|
| NFR-11 | No data loss: completed pieces stay valid after a crash, and resume data is written at least every 60 s and on graceful shutdown. |
| NFR-12 | The daemon recovers from client crashes. A client crash never affects transfers. |
| NFR-13 | Restoring the terminal is guaranteed on normal exit, Ctrl+C, SIGTERM and panic (section 13.10). |
| NFR-14 | Soak test: 72 h of continuous operation with 50 torrents. Memory growth is ≤ 10% after the first hour and there are no panics. |
| NFR-15 | Writes to the config and state files are atomic (write to a temporary file, fsync, rename). |

### 4.3 Compatibility

| ID | Requirement |
|---|---|
| NFR-16 | OS support: Linux (glibc 2.31+, plus musl static builds), macOS 12+ (x86_64 and arm64), Windows 10 1809+ (x86_64, arm64). |
| NFR-17 | TUI terminals tested: Windows Terminal, conhost (degraded), iTerm2, macOS Terminal, GNOME Terminal, Konsole, Alacritty, kitty, WezTerm, foot, tmux, screen. |
| NFR-18 | Minimum terminal size for the full TUI: 60×15. Below that, a compact mode (section 13.2). |
| NFR-19 | Android 8.0 (API 26)+ ; iOS 15+. |
| NFR-20 | Rust MSRV is pinned in `rust-toolchain.toml` and tested in CI. It is raised only in a minor release. |

### 4.4 Usability and accessibility

| ID | Requirement |
|---|---|
| NFR-21 | Every action reachable by keyboard in the TUI and GUI. |
| NFR-22 | Information is never shown by colour alone: states also have a text label or symbol. |
| NFR-23 | Works with `NO_COLOR` and with monochrome terminals. |
| NFR-24 | Error messages say what happened, why, and what to do next (section 12.6). |
| NFR-25 | The GUI meets WCAG 2.1 AA for contrast and supports screen readers (Tauri webview ARIA). |

### 4.5 Maintainability

| ID | Requirement |
|---|---|
| NFR-26 | `bark-core` has no dependency on any UI crate. CI checks this with `cargo tree`. |
| NFR-27 | Line coverage of `bark-core` ≥ 75%; branch logic in scheduler, RSS and filter ≥ 90%. |
| NFR-28 | `cargo clippy -- -D warnings`, `cargo fmt --check`, `cargo deny check` and `cargo audit` pass on every PR. |
| NFR-29 | Public items in `bark-core` and `bark-proto` are documented (`#![deny(missing_docs)]`). |

---

## 5. Architecture

### 5.1 Process model

The plan's one-shot commands (`bark add` now, `bark list` later in another shell) need a session that outlives each command. Bark therefore uses a **daemon/client** model:

- **`bark daemon`** owns the engine session, persistence, scheduler, RSS poller, watch folder, streaming server and, if enabled, the web UI.
- **Clients** (CLI commands, TUI, Tauri GUI, web UI in the browser) never touch the engine directly. They talk to the daemon through the local IPC protocol (section 8) or, for the web UI, through the REST API (section 9).
- **Auto-start.** Any client command that needs the daemon starts it in the background if it is not running. It waits up to 5 s for the socket to appear. `--no-autostart` turns this off.
- **Embedded mode.** `bark --embedded ...` runs a private session in the same process, for example in CI or a container where no background process is wanted. The session lives only as long as the command (for example `bark --embedded add <magnet> --wait`).
- **Service install.** `bark daemon install` writes a systemd user unit (Linux), a launchd agent (macOS) or a Task Scheduler entry (Windows) so the daemon starts at login. `bark daemon uninstall` removes it.
- **Desktop and mobile.** The Tauri app embeds the core and acts as the daemon itself. On desktop, if a standalone daemon is already running, the GUI connects to it as a client instead (section 15.3).

```mermaid
flowchart LR
  subgraph Clients
    CLI["bark CLI (one-shot)"]
    TUI["bark TUI (ratatui)"]
    GUI["Tauri GUI"]
    WEB["Browser (web UI)"]
  end
  subgraph Daemon["bark daemon"]
    IPC["IPC server (JSON-RPC)"]
    REST["bark-webui (axum REST + WS)"]
    CORE["bark-core"]
    ENG["librqbit engine"]
    DB[("SQLite state")]
    CFG[["config.toml"]]
  end
  CLI -- "Unix socket / named pipe" --> IPC
  TUI -- "Unix socket / named pipe" --> IPC
  GUI -- "Tauri IPC (embedded) or socket" --> IPC
  WEB -- "HTTPS + WebSocket" --> REST
  IPC --> CORE
  REST --> CORE
  CORE --> ENG
  CORE --> DB
  CORE --> CFG
  ENG --> NET["Peers / DHT / Trackers"]
```

### 5.2 Workspace layout

```
bark-torrent/
|-- Cargo.toml                 # workspace; license = "MIT OR Apache-2.0"
|-- rust-toolchain.toml
|-- deny.toml                  # cargo-deny: licenses, bans, advisories
|-- LICENSE-MIT
|-- LICENSE-APACHE
|-- README.md  CONTRIBUTING.md  CODE_OF_CONDUCT.md  SECURITY.md  CHANGELOG.md
|-- assets/branding/           # SVGs, ASCII dog, palette.md
|-- crates/
|   |-- core/      (bark-core)    engine wrapper, session, queue, config, persistence,
|   |                             scheduler, rss, streaming, filter, proxy, watch, maketorrent
|   |-- proto/     (bark-proto)   serde types shared by IPC, REST, GUI; versioned
|   |-- daemon/    (bark-daemon)  IPC server, lifecycle, service install, signals
|   |-- cli/       (bark-cli)     the `bark` binary: clap commands, output, tui/
|   `-- webui/     (bark-webui)   axum REST + WebSocket + embedded static frontend
|-- webui-frontend/            # small SPA (Svelte + TS) bundled into bark-webui
|-- src-tauri/                 # phase 4+
|-- ui/                        # phase 4+ GUI frontend (Svelte + TS; shares components with webui-frontend)
|-- fuzz/                      # cargo-fuzz targets
|-- tests/fixtures/            # test torrents, RSS feeds, filter lists
`-- .github/                   # workflows, issue templates, PR template, dependabot
```

The plan left the frontend as "React or Svelte". This spec picks **Svelte + TypeScript** for both the web UI and the GUI. It produces smaller bundles, which matters for the size budget of the embedded web UI, and lets the two share components.

### 5.3 Crate dependency rules

```
bark-cli ──► bark-proto ◄── bark-webui
   │            ▲              │
   ▼            │              ▼
bark-daemon ──► bark-core ◄────┘
```

- `bark-core` depends on no other Bark crate and no UI crate.
- `bark-proto` depends only on `serde`, `serde_json`, `time` and similar small crates. It is the only place where wire types are defined.
- `bark-cli` links `bark-daemon`, so one binary can run as client or as daemon (`bark daemon run`).
- `bark-webui` is an optional Cargo feature of `bark-daemon` (`webui`, on by default in release builds).

### 5.4 Concurrency model

- One multi-threaded tokio runtime in the daemon. Worker threads = CPU count, capped at 8.
- Disk I/O runs where the engine runs it. Bark's own blocking work (SQLite, hashing for torrent creation, file moves) uses `spawn_blocking`.
- Subsystems are tasks that communicate through channels. Each has a cancellation token tied to daemon shutdown:
  `SessionActor`, `QueueManager`, `Scheduler`, `RssPoller`, `WatchFolder`, `StreamServer`, `IpcServer`, `WebServer`, `StatsSampler`, `ResumeSaver`.
- **SessionActor** is the single writer of session state. All mutations go through its command channel (`mpsc`). This avoids lock contention and makes ordering deterministic for tests.
- Reads use a snapshot (`Arc<SessionSnapshot>`) published through `tokio::sync::watch`, refreshed at most every 250 ms.
- Events are published on a `tokio::sync::broadcast` channel (capacity 1024). Slow subscribers that lag are resynchronized with a fresh snapshot (section 7.4).

### 5.5 Graceful shutdown

On SIGTERM/SIGINT (Unix), Ctrl+C or a console close event (Windows), or the `daemon.shutdown` RPC:

1. Stop accepting new IPC and HTTP connections.
2. Send `DaemonShuttingDown` to subscribers.
3. Save resume data for all torrents.
4. Send `stopped` announces to trackers, with a 3 s overall timeout.
5. Flush SQLite and close the engine.
6. Remove the socket and pid files. Exit code 0.

A second signal during shutdown forces an exit after resume data is saved.

### 5.6 Engine capability spike (M1, week 1)

Before M1 work starts, a spike builds a minimal binary on librqbit and fills in this matrix. Each "No" needs a recorded decision.

| Capability | Needed by | Expected in librqbit | Fallback if missing |
|---|---|---|---|
| Magnet + metadata fetch | FR-ADD-01 | Yes | — |
| DHT | FR-NET-01 | Yes | — |
| HTTP/UDP trackers | FR-NET-03 | Yes | — |
| PEX | FR-NET-02 | [VERIFY-M1] | Contribute upstream |
| MSE/PE encryption | FR-NET-05 | [VERIFY-M1], possibly missing | Contribute upstream. If not feasible by M3, document as a known gap or reconsider libtorrent. |
| uTP | FR-NET-06 | [VERIFY-M1] | Ship TCP-only in v1.0 and document it |
| Global rate limits | FR-LIM-01 | [VERIFY-M1] | Token-bucket limiter in the core around engine I/O, if hooks exist |
| Per-torrent rate limits | FR-LIM-02 | [VERIFY-M1] | Same |
| File selection | FR-FILE-02 | Yes | — |
| File priority levels | FR-FILE-03 | [VERIFY-M1] | Selection plus piece ordering |
| Sequential / streaming piece order | FR-STR | Yes (librqbit has a streaming API) [VERIFY-M1] | — |
| UPnP | FR-NET-07 | [VERIFY-M1] | `igd-next` crate in the core |
| Bind to an interface or address | FR-PRX-03 | [VERIFY-M1] | Upstream patch: socket bind hook |
| SOCKS5 proxy for peers | FR-PRX-01 | [VERIFY-M1] | Upstream patch |
| IP filter hook (reject a peer before connecting) | FR-IPF | [VERIFY-M1] | Upstream patch: peer-filter callback |
| Persistence / fast resume | FR-LIFE-08 | Yes | — |
| BitTorrent v2 | FR-ADD-08 | [VERIFY-M1] | v1 only |

**Decision rule.** If three or more Must or Should items need large upstream work that the maintainers will not accept, the project re-evaluates libtorrent-rasterbar through FFI bindings before M2 starts. The `Engine` trait (6.1) keeps this switch contained to one module.

---

## 6. Core API

The core exposes an async Rust API. The daemon wraps it, and every other interface reaches it through the daemon. Signatures are normative in shape; names may change during implementation if the spec is updated.

### 6.1 Engine abstraction

```rust
/// Implemented by the librqbit adapter. A second implementation may wrap libtorrent.
#[async_trait]
pub trait Engine: Send + Sync + 'static {
    async fn add(&self, src: TorrentSource, opts: AddOptions) -> Result<EngineTorrentId, CoreError>;
    async fn pause(&self, id: EngineTorrentId) -> Result<(), CoreError>;
    async fn resume(&self, id: EngineTorrentId) -> Result<(), CoreError>;
    async fn remove(&self, id: EngineTorrentId, delete_files: bool) -> Result<(), CoreError>;
    async fn recheck(&self, id: EngineTorrentId) -> Result<(), CoreError>;
    async fn set_file_priorities(&self, id: EngineTorrentId, p: &[FilePriority]) -> Result<(), CoreError>;
    async fn set_limits(&self, scope: LimitScope, limits: RateLimits) -> Result<(), CoreError>;
    async fn set_sequential(&self, id: EngineTorrentId, on: bool) -> Result<(), CoreError>;
    async fn stream_reader(&self, id: EngineTorrentId, file: usize) -> Result<Box<dyn StreamReader>, CoreError>;
    fn stats(&self, id: EngineTorrentId) -> Option<EngineTorrentStats>;
    fn peers(&self, id: EngineTorrentId) -> Vec<PeerInfo>;
    fn trackers(&self, id: EngineTorrentId) -> Vec<TrackerInfo>;
    fn capabilities(&self) -> EngineCapabilities;
}
```

`EngineCapabilities` reports which features from 5.6 are available. Clients hide or disable controls that the engine cannot support and never fail silently.

### 6.2 Session API (public surface of `bark-core`)

```rust
pub struct Session { /* handle to SessionActor */ }

impl Session {
    pub async fn open(cfg: Config, paths: AppPaths) -> Result<Session, CoreError>;
    pub async fn shutdown(self) -> Result<(), CoreError>;

    // Torrents
    pub async fn add(&self, src: TorrentSource, opts: AddOptions) -> Result<AddOutcome, CoreError>;
    pub async fn list(&self, q: &ListQuery) -> Vec<TorrentSummary>;
    pub async fn get(&self, id: TorrentId) -> Result<TorrentDetails, CoreError>;
    pub async fn pause(&self, ids: Selector) -> Result<Vec<TorrentId>, CoreError>;
    pub async fn resume(&self, ids: Selector) -> Result<Vec<TorrentId>, CoreError>;
    pub async fn remove(&self, ids: Selector, delete_files: bool) -> Result<Vec<TorrentId>, CoreError>;
    pub async fn recheck(&self, ids: Selector) -> Result<(), CoreError>;
    pub async fn move_storage(&self, id: TorrentId, dest: PathBuf) -> Result<(), CoreError>;
    pub async fn set_files(&self, id: TorrentId, changes: Vec<FileChange>) -> Result<(), CoreError>;
    pub async fn set_torrent_options(&self, id: TorrentId, o: TorrentOptionsPatch) -> Result<(), CoreError>;
    pub async fn queue_move(&self, id: TorrentId, m: QueueMove) -> Result<(), CoreError>;
    pub async fn trackers_edit(&self, id: TorrentId, e: TrackerEdit) -> Result<(), CoreError>;

    // Global
    pub async fn set_global_limits(&self, l: RateLimits) -> Result<(), CoreError>;
    pub async fn set_alt_speed(&self, on: bool) -> Result<(), CoreError>;
    pub fn stats(&self) -> SessionStats;
    pub fn subscribe(&self) -> EventStream;           // see section 7
    pub fn snapshot(&self) -> Arc<SessionSnapshot>;

    // Config
    pub fn config(&self) -> Arc<Config>;
    pub async fn update_config(&self, patch: ConfigPatch) -> Result<Arc<Config>, CoreError>;

    // Subsystems (phase 3)
    pub fn scheduler(&self) -> &SchedulerApi;
    pub fn rss(&self) -> &RssApi;
    pub fn filter(&self) -> &FilterApi;
    pub fn streaming(&self) -> &StreamingApi;
    pub fn maker(&self) -> &TorrentMakerApi;
}

pub enum TorrentSource { Magnet(String), File(PathBuf), Bytes(Vec<u8>), Url(Url) }
pub enum Selector { One(TorrentId), Many(Vec<TorrentId>), All, Filter(ListQuery) }
```

### 6.3 Core types (summary)

| Type | Key fields |
|---|---|
| `TorrentId` | `u32`. Short, stable, never reused within one session store (10.2). |
| `TorrentState` | `FetchingMetadata`, `Queued`, `Checking`, `Downloading`, `Seeding`, `Paused`, `Completed` (stopped after goal), `Moving`, `Error(ErrorKind)` |
| `TorrentSummary` | id, info_hash, name, state, progress (0–1), size, downloaded, uploaded, down_rate, up_rate, eta_secs, ratio, peers (connected/total), seeds, labels, category, queue_pos, added_at, completed_at |
| `TorrentDetails` | summary + save_path, files, trackers, peers, piece_count, piece_size, comment, created_by, private, magnet, options |
| `FileEntry` | index, path (relative), size, progress, priority |
| `PeerInfo` | addr, client, flags (enc/utp/incoming/seed), progress, down_rate, up_rate, source (tracker/dht/pex/lsd/incoming) |
| `TrackerInfo` | url, tier, status, last_announce, next_announce, seeders, leechers, message |
| `SessionStats` | down_rate, up_rate, active, downloading, seeding, paused, peers, dht_nodes, free_disk, alt_speed_on, uptime |

### 6.4 Errors

`CoreError` is a `thiserror` enum. Each variant has a stable machine code. The code goes into JSON output, the IPC error data and REST responses, and it maps to a CLI exit code (12.5).

| Code | Meaning |
|---|---|
| `not-found` | No torrent with that ID or hash |
| `invalid-input` | Bad argument, unparsable rate, bad path |
| `invalid-torrent` | Malformed bencode, bad magnet, too large |
| `duplicate` | Already in the session (only an error if `--fail-on-duplicate`) |
| `io` | Filesystem error (with OS message) |
| `disk-full` | Not enough space |
| `permission-denied` | Path not writable, or outside the allowed roots (SEC-05) |
| `network` | Tracker/URL/fetch failure |
| `unsupported` | Not supported by the engine (see `EngineCapabilities`) |
| `conflict` | Operation not valid in the current state (for example moving while checking) |
| `daemon-unavailable` | Client could not reach or start the daemon |
| `protocol-mismatch` | Client and daemon versions are incompatible |
| `unauthorized` | Web UI/API authentication failure |
| `internal` | Bug. Logged with a backtrace; the message asks the user to report it. |

---

## 7. Event Model

### 7.1 Event types

```rust
pub enum Event {
    TorrentAdded(TorrentSummary),
    TorrentRemoved { id: TorrentId },
    TorrentStateChanged { id: TorrentId, old: TorrentState, new: TorrentState },
    TorrentProgress(Vec<ProgressDelta>),   // batched, see 7.2
    TorrentMetadataReady { id: TorrentId, name: String, size: u64, files: u32 },
    TorrentCompleted { id: TorrentId },
    TorrentError { id: TorrentId, kind: ErrorKind, message: String },
    SessionStats(SessionStats),
    LimitsChanged(RateLimits),
    AltSpeedChanged(bool),
    ConfigChanged(ConfigPatch),
    RssItemAdded { feed: FeedId, title: String, torrent: Option<TorrentId> },
    Notice { level: Level, message: String },   // shown in the TUI status line
    DaemonShuttingDown,
}

pub struct ProgressDelta {
    pub id: TorrentId, pub progress: f32, pub down_rate: u64, pub up_rate: u64,
    pub eta_secs: Option<u64>, pub peers: u16, pub seeds: u16, pub ratio: f32,
}
```

### 7.2 Rates and batching

- `TorrentProgress` is batched: one event per tick contains every torrent whose values changed. The default tick is 1 s, and clients may ask for 250 ms to 5 s.
- `SessionStats` is sent once per tick.
- State changes, adds, removes and errors are sent immediately (not batched).

### 7.3 Snapshot + delta

A client that subscribes first receives `Snapshot { seq, torrents, stats, config_version }`, then events with increasing `seq`. Clients apply deltas to their snapshot. This keeps the TUI, GUI and web UI consistent with each other, as the plan requires.

### 7.4 Backpressure

If a subscriber's buffer overflows (`broadcast::error::RecvError::Lagged`), the daemon drops the missed events and sends a new `Snapshot`. Clients MUST handle a snapshot arriving at any time. A slow subscriber never slows the engine or other subscribers.

---

## 8. Local IPC Protocol

### 8.1 Transport

| OS | Endpoint | Access control |
|---|---|---|
| Linux | `$XDG_RUNTIME_DIR/bark/bark.sock` (fallback `~/.local/state/bark/bark.sock`) | Directory `0700`, socket `0600`. Peer UID checked with `SO_PEERCRED`. |
| macOS | `~/Library/Application Support/bark/bark.sock` | Directory `0700`, socket `0600`. Peer UID checked with `getpeereid`. |
| Windows | Named pipe `\\.\pipe\bark-<user SID>` | DACL grants only the current user. `PIPE_REJECT_REMOTE_CLIENTS`. |

- Framing: newline-delimited JSON (one JSON-RPC 2.0 message per line). Maximum message size: 16 MiB.
- A pid/lock file (`bark.pid`, held with an advisory lock) stops two daemons from running for the same user and data directory.

### 8.2 Handshake

The first call MUST be `hello`:

```json
{"jsonrpc":"2.0","id":1,"method":"hello","params":{"client":"bark-cli","version":"1.0.0","protocol":1}}
```

Response: `{"daemon_version":"1.0.0","protocol":1,"min_protocol":1,"capabilities":{...}}`.
If `protocol` is outside `[min_protocol, protocol]`, the daemon returns error `protocol-mismatch`. The CLI then prints how to restart the daemon (`bark daemon restart`).

### 8.3 Methods

Each method maps 1:1 to the Session API (6.2). Parameters and results are the `bark-proto` types.

| Method | Params | Result |
|---|---|---|
| `hello` | client, version, protocol | daemon info |
| `torrent.add` | source (magnet / path / base64 bytes / url), options | `AddOutcome { id, duplicate }` |
| `torrent.list` | `ListQuery { filter, sort, labels, state }` | `[TorrentSummary]` |
| `torrent.get` | id, include: [files, peers, trackers] | `TorrentDetails` |
| `torrent.pause` / `torrent.resume` | selector | `[id]` |
| `torrent.remove` | selector, delete_files | `[id]` |
| `torrent.recheck` | selector | null |
| `torrent.move` | id, dest | null |
| `torrent.files.set` | id, changes | null |
| `torrent.options.set` | id, patch | null |
| `torrent.queue.move` | id, up/down/top/bottom | null |
| `torrent.trackers.edit` | id, add/remove/replace | null |
| `session.stats` | — | `SessionStats` |
| `session.limits.set` | `RateLimits` | null |
| `session.altspeed.set` | bool | null |
| `config.get` | key? | value or full config |
| `config.set` | key, value | updated value |
| `events.subscribe` | tick_ms, topics | stream of notifications `event` (snapshot first) |
| `events.unsubscribe` | — | null |
| `schedule.get` / `schedule.set` | — / Schedule | Schedule / null |
| `rss.feeds.list/add/remove/update` | … | … |
| `rss.rules.list/add/remove/update/test` | … | … |
| `filter.status/reload/update` | … | … |
| `stream.start` / `stream.stop` | id, file? | `{ url }` / null |
| `maker.create` | `MakeTorrentRequest` | job id; progress via events |
| `daemon.status` | — | version, uptime, pid, paths, webui url |
| `daemon.shutdown` | — | null |

Notifications from the daemon use method `event` with params `{ seq, event }`.

---

## 9. Remote Web UI and REST API

### 9.1 Behaviour

- Off by default (`[webui] enabled = false`).
- Default bind address `127.0.0.1:8960`. Binding to a non-loopback address requires a password to be set. The daemon refuses to start the web UI otherwise.
- HTTPS: the user provides a certificate and key, or Bark generates a self-signed certificate at first start (`rcgen`) and shows its SHA-256 fingerprint. Plain HTTP is allowed only on loopback.
- The single-page app is embedded in the binary (`rust-embed`, gzip/brotli). Target size of the compressed assets: ≤ 300 KB.

### 9.2 Authentication

| Mechanism | Details |
|---|---|
| Password login | `bark webui set-password` stores an Argon2id hash in config. Login returns a session cookie: `HttpOnly`, `Secure` (when over TLS), `SameSite=Strict`. Idle timeout 12 h, absolute timeout 7 d. |
| API tokens | `bark webui token create --name phone [--read-only]`. Tokens are 32 random bytes, shown once, stored hashed (SHA-256). Sent as `Authorization: Bearer <token>`. |
| Brute-force protection | 5 failed logins per IP per 5 min, then exponential backoff up to 15 min. |
| CSRF | Cookie-authenticated requests that change state require the `X-Bark-CSRF` header, which matches a token in a non-HttpOnly cookie. |
| Host and Origin checks | Requests whose `Host` is not in the allowlist (bind address, configured hostnames) are rejected. This blocks DNS rebinding. WebSocket upgrades check `Origin`. |

### 9.3 Endpoints (`/api/v1`)

| Method | Path | Description |
|---|---|---|
| POST | `/auth/login` | `{password}` → session cookie |
| POST | `/auth/logout` | End the session |
| GET | `/torrents?state=&label=&sort=&q=` | List torrents |
| POST | `/torrents` | Add: JSON `{magnet}` or `{url}`, or multipart with a `.torrent` file |
| GET | `/torrents/{id}` | Details (`?include=files,peers,trackers`) |
| PATCH | `/torrents/{id}` | Options, labels, limits, name |
| POST | `/torrents/{id}/pause` · `/resume` · `/recheck` | Actions |
| POST | `/torrents/actions` | Bulk action: `{action, ids}` |
| DELETE | `/torrents/{id}?delete_files=true` | Remove |
| PUT | `/torrents/{id}/files` | File selection and priority |
| GET | `/torrents/{id}/stream/{file}` | Stream a file (HTTP Range); token-auth links supported for media players |
| GET/PUT | `/session/limits` | Global limits |
| PUT | `/session/altspeed` | Toggle alt speed |
| GET | `/session/stats` | Totals |
| GET/PATCH | `/config` | Read or change settings; secret fields are write-only |
| GET/PUT | `/schedule` | Bandwidth schedule |
| CRUD | `/rss/feeds`, `/rss/rules` | RSS management |
| POST | `/rss/rules/{id}/test` | Dry-run a rule on the current feed items |
| GET | `/events` (WebSocket) | Snapshot + events, as in section 7 |
| GET | `/health` | `{status:"ok", version}`, no authentication, no sensitive data |

### 9.4 Errors

Every error response uses the same body:

```json
{ "error": { "code": "not-found", "message": "No torrent with id 42", "details": {} } }
```

HTTP status mapping: `invalid-input`/`invalid-torrent` → 400, `unauthorized` → 401, `permission-denied` → 403, `not-found` → 404, `conflict`/`duplicate` → 409, `unsupported` → 501, `disk-full`/`io`/`internal` → 500, too many requests → 429.

### 9.5 Web UI features (FR-WEB)

| ID | Requirement | Priority |
|---|---|---|
| FR-WEB-01 | Torrent list with live progress, sort, filter, search, multi-select bulk actions. | Must |
| FR-WEB-02 | Add by magnet, URL or file upload (drag and drop), with options. | Must |
| FR-WEB-03 | Details: files (with selection), peers, trackers, info. | Must |
| FR-WEB-04 | Settings, limits, alt speed, schedule editor, RSS manager. | Should |
| FR-WEB-05 | Responsive layout from 360 px phone width to desktop. Light and dark themes in the Bark palette. | Must |
| FR-WEB-06 | Works without any third-party CDN. All assets are served by the daemon. | Must |

---

## 10. Data Model and Persistence

### 10.1 File locations

Resolved with the `directories` crate (`ProjectDirs::from("org", "barktorrent", "bark")`).

| Item | Linux | macOS | Windows |
|---|---|---|---|
| Config | `~/.config/bark/config.toml` | `~/Library/Application Support/org.barktorrent.bark/config.toml` | `%APPDATA%\barktorrent\bark\config\config.toml` |
| State (SQLite, engine data) | `~/.local/share/bark/` | `~/Library/Application Support/org.barktorrent.bark/` | `%APPDATA%\barktorrent\bark\data\` |
| Logs | `~/.local/state/bark/logs/` | `~/Library/Logs/bark/` | `%LOCALAPPDATA%\barktorrent\bark\logs\` |
| Cache (RSS, filter lists) | `~/.cache/bark/` | `~/Library/Caches/org.barktorrent.bark/` | `%LOCALAPPDATA%\barktorrent\bark\cache\` |
| Default download dir | XDG Download dir, or `~/Downloads` | `~/Downloads` | `%USERPROFILE%\Downloads` |

Override all of them with `BARK_HOME=<dir>`, which puts everything under one directory. This is useful for portable installs, tests and containers.

### 10.2 SQLite schema (`bark.db`)

Uses `rusqlite` with WAL mode and `rusqlite_migration`. The engine's own resume data stays in its own store **[VERIFY-M1]**. Bark's database holds Bark's metadata, keyed by info hash.

```sql
CREATE TABLE torrents (
  id            INTEGER PRIMARY KEY,          -- user-facing TorrentId, AUTOINCREMENT semantics
  info_hash     TEXT NOT NULL UNIQUE,         -- hex, v1 or v2
  name_override TEXT,
  save_path     TEXT NOT NULL,
  category      TEXT REFERENCES categories(name) ON DELETE SET NULL,
  queue_pos     INTEGER NOT NULL,
  user_paused   INTEGER NOT NULL DEFAULT 0,
  sequential    INTEGER NOT NULL DEFAULT 0,
  limit_down    INTEGER, limit_up INTEGER, max_peers INTEGER,
  ratio_goal    REAL, seed_time_goal INTEGER,
  source        TEXT NOT NULL,                -- magnet|file|url|rss|watch
  added_at      INTEGER NOT NULL, completed_at INTEGER,
  uploaded_total INTEGER NOT NULL DEFAULT 0, downloaded_total INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE torrent_labels (torrent_id INTEGER REFERENCES torrents(id) ON DELETE CASCADE,
                             label TEXT NOT NULL, PRIMARY KEY (torrent_id, label));
CREATE TABLE categories (name TEXT PRIMARY KEY, save_path TEXT NOT NULL);
CREATE TABLE rss_feeds (id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, name TEXT,
                        interval_secs INTEGER NOT NULL DEFAULT 900, enabled INTEGER NOT NULL DEFAULT 1,
                        etag TEXT, last_modified TEXT, last_checked INTEGER, last_error TEXT);
CREATE TABLE rss_rules (id INTEGER PRIMARY KEY, name TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1,
                        feed_ids TEXT NOT NULL,        -- JSON array, empty = all feeds
                        include_re TEXT NOT NULL, exclude_re TEXT,
                        episode_filter TEXT, smart_episode INTEGER NOT NULL DEFAULT 1,
                        save_path TEXT, category TEXT, labels TEXT, add_paused INTEGER NOT NULL DEFAULT 0,
                        last_match INTEGER);
CREATE TABLE rss_history (feed_id INTEGER, guid TEXT NOT NULL, title TEXT, matched_rule INTEGER,
                          episode_key TEXT, seen_at INTEGER NOT NULL, PRIMARY KEY (feed_id, guid));
CREATE TABLE schedule (day INTEGER NOT NULL, hour INTEGER NOT NULL, mode TEXT NOT NULL,
                       PRIMARY KEY (day, hour));     -- mode: normal|alt|off
CREATE TABLE api_tokens (id INTEGER PRIMARY KEY, name TEXT NOT NULL, hash TEXT NOT NULL,
                         read_only INTEGER NOT NULL, created_at INTEGER, last_used INTEGER);
CREATE TABLE stats_daily (day TEXT PRIMARY KEY, downloaded INTEGER, uploaded INTEGER);
```

- Torrent IDs are never reused. A removed torrent's ID is retired. `sqlite_sequence` (AUTOINCREMENT) makes sure of this.
- At startup the daemon reconciles the database with the engine store. Torrents found only in the engine are adopted with new IDs. Rows with no engine torrent are dropped with a warning.

### 10.3 Integrity and backup

- `PRAGMA integrity_check` at startup when the previous shutdown was unclean.
- If the database is corrupt: move it to `bark.db.corrupt-<ts>`, rebuild the torrent list from the engine store, and warn the user. RSS history, labels and stats from the old file are lost, and the warning says so.
- `bark backup <file.tar.zst>` and `bark restore <file>` export or import config, database and engine resume data.

---

## 11. Configuration

### 11.1 Precedence

`command-line flag` > `environment variable` > `config.toml` > built-in default.

Environment variables: `BARK_<SECTION>_<KEY>` in upper case, for example `BARK_LIMITS_DOWNLOAD=5M`, `BARK_NETWORK_PORT=51413`. Special variables: `BARK_HOME`, `BARK_CONFIG` (path to the config file), `BARK_LOG` (tracing filter), `NO_COLOR`, `BARK_SOCKET`.

### 11.2 Schema (`config.toml`, with defaults)

```toml
schema_version = 1

[general]
download_dir      = "~/Downloads"     # '~' expanded; must exist or be creatable
incomplete_dir    = ""                # empty = same as download_dir
allowed_roots     = []                # empty = download_dir + categories; see SEC-05
start_paused      = false
confirm_remove    = true
part_suffix       = false
watch_dir         = ""                # empty = disabled
watch_after_add   = "move"            # move | delete
on_complete_cmd   = []                # argv list, placeholders %N %F %D %I %L
scan_cmd          = []                # antivirus hook (FR-INT-05)
notify_desktop    = false

[limits]
download          = "unlimited"       # e.g. "5M", "800K"
upload            = "unlimited"
alt_download      = "1M"
alt_upload        = "200K"
max_peers_global  = 500
max_peers_torrent = 80
max_half_open     = 50
upload_slots_torrent = 8

[queue]
max_active_downloads = 5
max_active_seeds     = 5
max_active_total     = 10
ignore_slow_torrents = true           # torrents below 2 KB/s do not count toward slots
slow_threshold       = "2K"

[seeding]
ratio_goal      = 0.0                 # 0 = off
seed_time_goal  = "0"                 # duration, e.g. "48h"; "0" = off
goal_action     = "pause"             # pause | remove | remove-with-data

[network]
port            = 0                   # 0 = random in [port_min, port_max] chosen once and saved
port_min        = 49160
port_max        = 65534
upnp            = true
dht             = true
pex             = true
lsd             = true
utp             = true
encryption      = "prefer"            # prefer | require | disable
ipv6            = true
interface       = ""                  # bind to interface name (e.g. "wg0") or IP; see FR-PRX
kill_switch     = false               # if interface set and goes down, stop all traffic
announce_ip     = ""

[proxy]
type            = "none"              # none | socks5 | http
host            = ""
port            = 0
username        = ""
password        = ""                  # stored in config; file is 0600. OS keyring support: see 18.3
proxy_peers     = true
proxy_trackers  = true

[ipfilter]
enabled         = false
path            = ""                  # local file (.dat, .p2p, .txt, gz)
url             = ""                  # optional remote list
update_interval = "7d"
apply_to_trackers = false

[scheduler]
enabled         = false               # grid stored in DB (schedule table)

[rss]
enabled         = true
default_interval = "15m"
max_items_per_feed = 200

[streaming]
bind            = "127.0.0.1"
port            = 0                   # 0 = ephemeral
readahead       = "32M"
player          = []                  # argv; empty = OS default handler

[webui]
enabled         = false
bind            = "127.0.0.1:8960"
password_hash   = ""                  # set via `bark webui set-password`
tls_cert        = ""
tls_key         = ""
self_signed     = true
allowed_hosts   = []

[tui]
theme           = "bark"              # bark | bark-light | mono | custom path
color           = "auto"              # auto | truecolor | 256 | 16 | never
refresh_ms      = 1000
show_banner     = true
splash_on_first_run = true
history_size    = 1000
units           = "binary"            # binary (MiB) | decimal (MB)

[log]
level           = "info"
max_files       = 7
max_size        = "10M"
```

### 11.3 Validation and reload

- Unknown keys produce a warning that names the key and the nearest valid key ("did you mean …?"). Bark still starts.
- Invalid values (bad rate, port out of range, path not writable) produce an error with the key name, line number (from `toml_edit` spans) and the expected format. The daemon refuses to start and keeps running with the previous config if this happens on reload.
- `bark config set` edits the file with `toml_edit` so comments and formatting are kept.
- The daemon watches `config.toml` (`notify` crate, 500 ms debounce) and applies changes live. Settings that need a restart (port, interface, web UI bind) are reported as `restart-required` in `bark config set` output and as a TUI notice.
- `schema_version` drives automatic migration of older config files. The original is saved as `config.toml.bak-v<n>` first.

---

## 12. CLI Specification

Built with `clap` v4 (derive). One binary, `bark`.

### 12.1 Global flags

| Flag | Meaning |
|---|---|
| `--json` | Machine-readable output (Appendix D). Implies no colour and no progress bars. |
| `--plain` | Plain text: no colour, no progress bars, no Unicode box drawing. |
| `--color <auto\|always\|never>` | Override colour detection. |
| `-q, --quiet` / `-v, --verbose` (repeatable) | Less or more output. |
| `--config <path>` | Use another config file. |
| `--socket <path>` | Connect to another daemon socket. |
| `--no-autostart` | Fail with `daemon-unavailable` instead of starting the daemon. |
| `--embedded` | Run an in-process session (5.1). |
| `-h, --help`, `-V, --version` | Help, version (`bark 1.0.0 (abc1234 2026-…)`). `--version --json` includes the engine version and enabled features. |

### 12.2 Commands

| Command | Description | Key options |
|---|---|---|
| `bark` | Start the TUI (if stdout is a TTY). Otherwise print `bark list` and a hint. | `--splash` |
| `bark add <src>...` | Add one or more magnets, files, URLs or `-` for stdin. | `-o/--save-path`, `--paused`, `--files 1,3-5`, `--sequential`, `--label`, `--category`, `--limit-down`, `--limit-up`, `--skip-check`, `--wait` (block until complete, with a progress bar), `--fail-on-duplicate` |
| `bark list` (`ls`) | List torrents. | `--state`, `--label`, `--filter <text>`, `--sort <field>[:desc]`, `--columns`, `--watch` (refresh in place) |
| `bark info <id>` | Show details. | `--files`, `--peers`, `--trackers`, `--all` |
| `bark pause <ids\|--all>` | Pause. | |
| `bark resume <ids\|--all>` | Resume. | `--force` (ignore the queue) |
| `bark remove <ids>` (`rm`) | Remove. | `--delete-files`, `-y/--yes` (skip confirmation) |
| `bark recheck <ids>` | Force recheck. | |
| `bark move <id> <dest>` | Move data. | |
| `bark files <id>` | List files, or change them. | `--select 1,2`, `--deselect 3`, `--priority high:1,2` |
| `bark queue <id> <up\|down\|top\|bottom>` | Change queue position. | |
| `bark label <id> add\|rm <label>` | Manage labels. | |
| `bark trackers <id> [add\|rm <url>]` | Show or edit trackers. | |
| `bark limit [down\|up] [<rate>]` | Show or set global limits. With `--torrent <id>`: per-torrent. | `--alt` (set the alt limits), `--alt-on`/`--alt-off` |
| `bark stats` | Session totals. | `--watch` |
| `bark stream <id> [file]` | Start a stream and print its URL. | `--open` (start the player) |
| `bark schedule show\|set\|enable\|disable` | Scheduler (14.2). | `set "mon-fri 08-23 alt"` |
| `bark rss feed add\|rm\|list\|refresh`, `bark rss rule add\|rm\|list\|test` | RSS (14.3). | |
| `bark filter status\|update\|test <ip>` | IP filter (14.4). | |
| `bark create <path>` | Create a `.torrent` (14.6). | `-t <tracker>...`, `--private`, `--piece-size`, `-o <out>`, `--comment`, `--web-seed`, `--seed` (add and seed it) |
| `bark config get\|set\|unset\|list\|path\|edit\|validate` | Settings. | |
| `bark webui enable\|disable\|set-password\|token create\|token list\|token revoke\|url` | Web UI. | |
| `bark daemon run\|start\|stop\|restart\|status\|install\|uninstall\|logs` | Daemon control. | `run` stays in the foreground (for systemd, Docker) |
| `bark completions <shell>` | Print shell completions. | bash, zsh, fish, powershell, elvish |
| `bark doctor` | Diagnostics (20.3). | `--bundle <file>` |
| `bark backup <file>` / `bark restore <file>` | Back up or restore state (10.3). | |

### 12.3 Selecting torrents

Anywhere a command takes `<ids>`, it also accepts:

- Ranges and lists: `3`, `1,4,7`, `2-6`.
- An info hash prefix with at least 6 hex characters: `a1b2c3`. If the prefix matches more than one torrent, the command fails with `invalid-input` and lists the matches.
- `--all`, or `--state <state>`, or `--label <l>`.

### 12.4 Output modes

- **TTY detection.** If stdout is not a terminal (pipe, file, CI), colour, spinners and progress bars are off, and tables use plain columns separated by two spaces. `--json` is unaffected.
- `NO_COLOR` (any non-empty value) turns colour off. `FORCE_COLOR`/`--color always` turns it on.
- Tables fit the terminal width: the name column shrinks with a middle ellipsis (`Ubuntu-24…amd64.iso`) before any other column is hidden.
- Sizes and rates use binary units by default (`MiB`, `MiB/s`). `units = "decimal"` switches to MB.
- Long-running commands (`add --wait`, `create`, `list --watch`) show `indicatif` progress bars when stdout is a TTY. Without a TTY they print one line per 10% of progress.
- Messages go to stderr; results go to stdout. This lets `bark add x --json | jq` work.

### 12.5 Exit codes

| Code | Meaning |
|---|---|
| 0 | Success |
| 1 | General or internal error |
| 2 | Usage error (bad flags or arguments; clap default) |
| 3 | Not found |
| 4 | Invalid input or invalid torrent |
| 5 | Daemon unavailable or protocol mismatch |
| 6 | I/O, disk-full or permission error |
| 7 | Network error |
| 8 | Duplicate (only with `--fail-on-duplicate`) |
| 9 | Unsupported by the engine |
| 10 | Operation cancelled by the user (declined confirmation, Ctrl+C during `--wait`) |
| 11 | Partial success: a bulk operation that failed for some IDs (details in output) |

### 12.6 Error message format

```
error: could not add torrent: the file is not a valid .torrent
  ┌ file: ~/Downloads/broken.torrent
  └ cause: bencode parse error at byte 1834: unexpected end of input
hint: re-download the file, or add it from its magnet link instead
```

With `--json`: `{"ok":false,"error":{"code":"invalid-torrent","message":"…","hint":"…"}}`.

### 12.7 Confirmations

Destructive commands (`remove --delete-files`, `remove --all`, `restore`) ask `Remove 3 torrents and delete 12.4 GiB of data? [y/N]` when stdin is a TTY. In non-interactive mode they fail with exit code 10 unless `-y/--yes` is given.

---

## 13. TUI Specification

Built with `ratatui` + `crossterm`. Prompt input uses `tui-textarea`. It is a full-screen alternate-screen app that is also a daemon client. Quitting the TUI does not stop downloads.

### 13.1 Layout

```
┌─ banner (5 rows, collapsible) ─────────────────────────────────────────────┐
│  / \__                                                                       │
│ (    @\___      Bark Torrent v1.0.0                                          │
│ /         O     open-source torrent client                                   │
│/   (_____/      ~/Downloads                                                  │
│/_____/   U                                                                   │
├─ torrent list (flex) ──────────────────────────────┬─ details (optional) ────┤
│ ▶ 1 Ubuntu-24.04.iso    ████████░░░░  64%  12.4 MiB/s  ETA 2m │ Files Peers… │
│   2 Big.Buck.Bunny.mkv  ██████████░░  91%   3.1 MiB/s  ETA 40s│              │
│   3 linux-6.8.tar.xz    seeding        ↑ 850 KiB/s  ratio 1.7 │              │
├─ notice line (1 row, transient) ───────────────────────────────────────────┤
│ ✔ Added "debian-12.iso" (id 4)                                              │
├─ prompt (1–5 rows, grows with input) ──────────────────────────────────────┤
│ > /add magnet:?xt=urn:btih:…                                                │
├─ status bar (1 row) ───────────────────────────────────────────────────────┤
│ 3 torrents │ ↓ 15.5 MiB/s │ ↑ 850 KiB/s │ 42 peers │ alt off │ ? help      │
└────────────────────────────────────────────────────────────────────────────┘
```

- The banner collapses automatically after the first torrent is selected or once the terminal is under 30 rows. `Ctrl+B` toggles it.
- The details panel opens on the right when the terminal is at least 140 columns wide, otherwise at the bottom (taking 50% of the list area). `Enter` opens it; `Esc` closes it.

### 13.2 Responsive rules

| Terminal size | Behaviour |
|---|---|
| ≥ 120 cols | All columns: ID, name, bar, %, size, ↓, ↑, ETA, peers, ratio, label |
| 80–119 cols | Hide size, peers and label |
| 60–79 cols | Name, short bar (6 cells), %, ↓, ETA |
| < 60 cols or < 15 rows | Compact mode: one line per torrent (`name %`), no banner, single-line prompt. A notice suggests a larger window. |

Resize events re-layout immediately with no flicker (one frame).

### 13.3 Torrent list

- Each row shows a state symbol and label so meaning does not depend on colour: `↓` downloading, `↑` seeding, `‖` paused, `…` queued, `⟳` checking, `?` fetching metadata, `✖` error, `✔` completed.
- Progress bar: 1/8-block Unicode glyphs in truecolor/256 mode; `#` and `-` in plain/ASCII mode (`[########----]`, as in the plan mockup).
- Selection: highlighted row (orange background, navy text) plus a `▶` marker.
- Multi-select: `Space` toggles a mark; actions apply to all marked torrents.
- Sort: `s` cycles the sort field, `S` reverses the order. Filter: `f` opens a filter popup (state, label); `Ctrl+F` or `/filter <text>` filters by name.
- Virtualised rendering: only visible rows are built each frame (NFR-07).
- Spinners (braille, 80 ms) for rows in `fetching-metadata`, `checking` and `moving`.

### 13.4 Details panel

Tabs, switched with `Tab`/`Shift+Tab` or `1`–`4`:

1. **Files.** A tree with size, progress and priority. `Space` toggles selection, `+`/`-` change priority, `o` opens the file.
2. **Peers.** Address, client, flags, progress, rates, source. Sorted by download rate.
3. **Trackers.** URL, status, seeds/leechers, next announce, message.
4. **Info.** Hash (press `c` to copy it), magnet (`m` copies it), save path, size, pieces, created by, comment, added/completed times, ratio, limits.

Copying to the clipboard uses OSC 52 where the terminal supports it, falling back to `arboard`.

### 13.5 Prompt

- `/` focuses the prompt from list mode. `Esc` returns to the list. When the prompt is focused, typing a non-slash line is treated as an add if it looks like a magnet, URL or existing path. Otherwise it shows "Unknown input. Type /help".
- Multi-line paste is supported. Each pasted magnet or path is added separately, after a confirmation that shows how many were found.
- **History**: `Up`/`Down` in the prompt. Kept in `history` in the state dir, up to `history_size` entries, deduplicated. Lines starting with a space are not saved.
- **Tab completion**: slash commands, subcommands, torrent IDs (with name hints), labels, config keys, and filesystem paths for `/add` and `/move`. Several matches show a popup menu above the prompt.
- **Inline hints**: as you type `/limit `, a dim hint shows `down|up <rate>`.
- **Emacs-style editing**: `Ctrl+A/E/K/U/W`, `Alt+B/F`; `Ctrl+R` reverse history search.

### 13.6 Slash commands

| Command | Action |
|---|---|
| `/add <magnet\|path\|url> [--paused] [--to <dir>] [--seq]` | Add. Without options, opens a small add dialog showing the file list once metadata is known. |
| `/list [state]` | Reset filters, or filter by state. |
| `/info <id>` | Open details for that ID. |
| `/pause [id…\|all]`, `/resume [id…\|all]` | Selected torrent if no ID. |
| `/remove [id…] [--delete-files]` | Confirmation dialog (13.7). |
| `/recheck [id]`, `/move <id> <dir>` | |
| `/limit down\|up <rate>`, `/limit alt on\|off` | Global limits. |
| `/schedule` | Opens the schedule editor (7×24 grid, arrow keys, `n`/`a`/`x` set normal/alt/off). |
| `/rss` | Opens the RSS manager: feeds, rules, preview of matches. |
| `/stream <id> [file]` | Starts a stream, shows its URL and opens the player. |
| `/filter <text>` | Name filter. |
| `/label <id> <add\|rm> <label>` | Labels. |
| `/config [key [value]]` | Without arguments: a settings screen with sections. With a key: show it. With a value: set it. |
| `/webui` | Show web UI status, URL and certificate fingerprint. |
| `/theme <name>` | Switch theme live. |
| `/help [command]` | Help overlay. |
| `/quit` | Exit the TUI. The daemon keeps running. |
| `/quit --stop` | Exit and stop the daemon, after confirmation. |

### 13.7 Keyboard shortcuts (list mode)

| Key | Action |
|---|---|
| `↑`/`↓`, `k`/`j` | Move selection |
| `PgUp`/`PgDn`, `Home`/`End`, `g`/`G` | Jump |
| `Enter` | Open/close details |
| `Space` | Mark or unmark for multi-select |
| `p` | Pause/resume selected (or marked) |
| `d` | Remove with confirmation; dialog offers "Remove" / "Remove and delete files" / "Cancel" (default: Cancel) |
| `a` | Open the add dialog (focuses the prompt with `/add `) |
| `r` | Recheck (with confirmation) |
| `l` | Set limits for the selected torrent |
| `s` / `S` | Sort field / reverse |
| `f` | Filter popup |
| `t` | Toggle alt speed |
| `/` | Focus the prompt |
| `?` | Help overlay |
| `Ctrl+B` | Toggle banner |
| `Ctrl+L` | Redraw screen |
| `q`, `Ctrl+C` | Quit TUI. `Ctrl+C` while a dialog is open closes the dialog first. |

Key bindings can be changed in `[tui.keys]` in the config, for example `pause = "p"`.

### 13.8 Theme and colour

- Theme tokens are defined in Appendix A, with mappings for each colour depth.
- Colour depth detection: `COLORTERM=truecolor|24bit` gives truecolor. Otherwise `TERM` containing `256color` gives 256 colours. Otherwise 16 colours. `NO_COLOR` or `color = "never"` gives monochrome, using bold, reverse and underline for emphasis.
- The `bark` theme uses a dark base. `bark-light` exists for light terminals. Neither theme paints the full background: the TUI uses the terminal's own background and colours only accents, so it looks right on any terminal theme.
- On Windows conhost without VT support, Bark falls back to 16 colours.

### 13.9 States and feedback

- Every slash command gives feedback in the notice line: `✔` success (green/orange), `✖` error (red, stays until the next key press), `ℹ` info (fades after 4 s).
- Loading states use spinners (connecting to daemon, fetching metadata).
- Daemon connection lost: a banner "Disconnected from daemon — reconnecting…" with retry backoff (0.5 s → 5 s). The view stays, greyed out, until the connection is back.
- Empty state: when there are no torrents, show "No torrents yet. Paste a magnet link or type /add <file>" in the list area.

### 13.10 Terminal safety

- Raw mode, alternate screen, bracketed paste, mouse capture (on by default; `tui.mouse = false` turns it off) and focus events are enabled through one guard object. Its `Drop` restores everything.
- A panic hook restores the terminal before printing the panic message and the log file path.
- SIGTSTP (Ctrl+Z) on Unix restores the terminal, suspends, and redraws on SIGCONT.
- SIGTERM and SIGHUP restore the terminal and exit 0.

### 13.11 Mouse

Click to select; double-click to open details; scroll wheel to scroll; click on tabs; click on the column header to sort.

---

## 14. Premium Features

### 14.1 Sequential download and streaming (FR-STR)

| ID | Requirement |
|---|---|
| FR-STR-01 | Sequential mode per torrent: pieces are requested in order. Rarest-first stays in use for the endgame. |
| FR-STR-02 | Streaming server: an HTTP server on `streaming.bind` (loopback by default) serves `GET /stream/<token>/<file-index>/<filename>` with `Range` support (206 Partial Content, `Accept-Ranges: bytes`, correct `Content-Type` from the extension). |
| FR-STR-03 | Read-ahead: a read at byte offset N raises the priority of pieces covering `[N, N + readahead]` to the highest level. Seeking moves the window. Reads block (with a 60 s timeout) until the needed piece is verified. |
| FR-STR-04 | The first and last pieces of the file are fetched first, because many containers (MP4 `moov`, MKV cues) need them. |
| FR-STR-05 | `/stream` and `bark stream --open` start the player from `streaming.player`, or the OS default handler for the URL (`xdg-open`, `open`, `start`). The player starts once 2% or 8 MiB (whichever is smaller) of the read-ahead window is ready. |
| FR-STR-06 | Stream URLs carry a random 128-bit token that is valid while the stream session is alive. When the server is bound to a non-loopback address, it requires that token. |
| FR-STR-07 | The web UI exposes streaming through `/api/v1/torrents/{id}/stream/{file}` for browser playback of formats the browser supports. |

AC: on a test swarm, seeking to 80% of a 1 GiB file returns the first bytes within 5 s.

### 14.2 Bandwidth scheduler (FR-SCH)

| ID | Requirement |
|---|---|
| FR-SCH-01 | A weekly grid of 7 days × 24 hours. Each cell is `normal` (global limits), `alt` (alt limits) or `off` (pause all transfers except torrents marked "ignore schedule"). |
| FR-SCH-02 | Evaluated in local time. It reacts to clock, time-zone and DST changes within 60 s. When clocks go back, the repeated hour takes its grid value; the skipped hour when clocks go forward is simply skipped. |
| FR-SCH-03 | A manual alt-speed toggle overrides the schedule until the next schedule change. |
| FR-SCH-04 | Text syntax for the CLI: `bark schedule set "mon-fri 08-23 alt; sat,sun 00-24 normal; * 02-06 off"`. Rules are applied in order; later rules win. |
| FR-SCH-05 | The TUI and GUI show the current mode and the time of the next change in the status bar. |

Implementation: a pure function `mode_at(grid, local_datetime) -> Mode`, unit-tested with property tests, plus a timer task that sleeps until the next hour boundary or the next clock change, whichever comes first.

### 14.3 RSS feeds and auto-download (FR-RSS)

| ID | Requirement |
|---|---|
| FR-RSS-01 | Feeds: RSS 2.0 and Atom (`feed-rs`). Per-feed interval (minimum 5 min, default 15 min). Uses conditional GET (`ETag`/`If-Modified-Since`), sends a generic User-Agent `BarkTorrent/<version>`, and backs off on errors (×2 up to 6 h). |
| FR-RSS-02 | The torrent link is taken from, in order: `enclosure` with type `application/x-bittorrent`, a magnet link, `torrent:magnetURI`, then `link`. |
| FR-RSS-03 | Rules: include regex (required), exclude regex, feeds (all or a list), episode filter (`S01E01-S01E10`, `1x05-`), save path, category, labels, add paused. |
| FR-RSS-04 | Smart episode filter: extracts `(show, season, episode)` from the title and downloads each episode once, preferring the first match. A later "PROPER"/"REPACK" is allowed if the rule enables it. |
| FR-RSS-05 | History: every GUID seen is recorded, so an item is never added twice even after a restart. History older than 90 days is pruned (configurable). |
| FR-RSS-06 | Dry run: `bark rss rule test <id>` and the TUI/GUI preview show which current items match, without adding anything. |
| FR-RSS-07 | Regexes are compiled with the `regex` crate, which runs in linear time, so a user rule cannot cause catastrophic backtracking. Size limit 64 KiB. |
| FR-RSS-08 | Feed size limit 5 MiB, 30 s timeout, max 200 items per feed per refresh. |

### 14.4 IP filtering (FR-IPF)

| ID | Requirement |
|---|---|
| FR-IPF-01 | Formats: eMule `ipfilter.dat` (`start - end , level , desc`, levels < 128 are blocked), PeerGuardian P2P text (`desc:start-end`) and CIDR lists. Gzip-compressed files are accepted. |
| FR-IPF-02 | Blocked peers are refused before a connection is made, for both incoming and outgoing connections. **[VERIFY-M1]** for the engine hook. |
| FR-IPF-03 | Ranges are stored in a sorted, merged interval list with binary search. 1 million ranges load in under 2 s and use under 32 MiB. |
| FR-IPF-04 | Auto-update from `ipfilter.url` every `update_interval`. The new list is swapped in atomically. A failed or invalid download keeps the previous list. |
| FR-IPF-05 | `bark filter test <ip>` reports whether the IP is blocked and by which range. The number of blocked connections is shown in `bark filter status`. |

### 14.5 Proxy and VPN interface binding (FR-PRX)

| ID | Requirement |
|---|---|
| FR-PRX-01 | SOCKS5 (with optional username/password) and HTTP CONNECT proxies for peer and tracker connections. **[VERIFY-M1]** |
| FR-PRX-02 | When a proxy is active and `proxy_peers = true`, incoming connections, DHT and LSD are turned off unless the proxy supports UDP ASSOCIATE (SOCKS5). This prevents leaks. |
| FR-PRX-03 | Bind to an interface by name (`wg0`, `tun0`, a Windows adapter name) or by IP. All peer, tracker and DHT sockets are bound to it. **[VERIFY-M1]** |
| FR-PRX-04 | Kill switch: when `kill_switch = true` and the bound interface disappears or loses its address, all transfers pause within 2 s and the status bar shows `⚠ VPN down`. They resume automatically when the interface returns. |
| FR-PRX-05 | Leak test: `bark doctor --network` reports which interface and public IP the daemon uses. Finding the public IP needs an outside service, so it runs only when the user asks for it explicitly. |

### 14.6 Torrent creation (FR-MK)

| ID | Requirement |
|---|---|
| FR-MK-01 | Create v1 torrents from a file or directory. v2/hybrid if the engine or the `bark-core` maker supports it. |
| FR-MK-02 | Options: trackers (tiers), web seeds (BEP 19), private flag, piece size (auto: about 1,500–2,500 pieces, 16 KiB–16 MiB), comment, source tag, creator string. |
| FR-MK-03 | Hashing runs on multiple threads with progress reporting and can be cancelled. |
| FR-MK-04 | Hidden files and patterns from `--exclude` are skipped. Symlinks are not followed by default. |
| FR-MK-05 | `--seed` adds the new torrent straight to the session with the source path as its save path. |

---

## 15. Desktop GUI (Tauri 2)

### 15.1 Scope (M4)

| ID | Requirement | Priority |
|---|---|---|
| FR-GUI-01 | Main window: toolbar (add, pause, resume, remove, settings), sidebar (state filters, labels, categories), torrent table, details pane (tabs as in 13.4), status bar. | Must |
| FR-GUI-02 | Add dialog: magnet/URL field, file picker, drag and drop onto the window, file tree with selection once metadata is ready, save path, options. | Must |
| FR-GUI-03 | Settings window covering all of `config.toml`, grouped as in 11.2, with validation messages. | Must |
| FR-GUI-04 | System tray: speeds in the tooltip, menu (show/hide, pause all, resume all, alt speed, quit). Closing the window minimises to the tray (configurable). | Must |
| FR-GUI-05 | Autostart at login (option, off by default). | Should |
| FR-GUI-06 | `.torrent` and `magnet:` associations. Single instance: a second launch forwards its arguments to the running instance. | Must |
| FR-GUI-07 | Light and dark themes following the OS, in the Bark palette. | Must |
| FR-GUI-08 | Keyboard shortcuts matching the TUI where they make sense (Space, Delete, Ctrl+O, Ctrl+V adds a magnet from the clipboard). | Should |
| FR-GUI-09 | Built-in player (plan item, "Could"): an HTML5 `<video>` element pointed at the streaming server, for codecs the platform webview supports. Otherwise "Open in external player". | Could |
| FR-GUI-10 | Updater: checks GitHub Releases for signed updates (Tauri updater). Off by default, opt-in at first start (PRV-03). | Should |

### 15.2 IPC

Tauri commands mirror the JSON-RPC methods (8.3) one to one and use the `bark-proto` types. TypeScript types are generated from Rust with `ts-rs` or `specta` into `ui/src/lib/ipc.ts`. Events come through a Tauri event channel with the same snapshot + delta protocol.

### 15.3 Daemon coexistence

At start, the GUI checks for a running daemon socket. If one exists, the GUI acts as a client (and so does the TUI, so both show the same torrents). If not, the GUI hosts the core in-process and opens the same IPC socket, so `bark` commands still work while the GUI is open.

### 15.4 Size budget

The installer is ≤ 15 MB on Windows/macOS, excluding the OS webview. Idle memory with the window hidden is ≤ 80 MB.

---

## 16. Android

| ID | Requirement |
|---|---|
| FR-AND-01 | The core runs inside a foreground service (`dataSync` foreground-service type, chosen according to Android 14+ rules) with a persistent notification showing speeds and Pause all / Quit actions. |
| FR-AND-02 | Storage: the default save location is app-specific storage. The user can choose a folder through the Storage Access Framework. Writes to SAF trees go through a platform adapter in `src-tauri/src/platform/android.rs`. **Risk:** the engine expects normal file paths; see 25.1. |
| FR-AND-03 | Requests `POST_NOTIFICATIONS` (Android 13+). Prompts the user to exclude the app from battery optimisation, with an explanation. |
| FR-AND-04 | Intent filters for `magnet:` links and `application/x-bittorrent` files (open and share). |
| FR-AND-05 | Network rules: an option for Wi-Fi only (default on) and an option to download only while charging. Reacts to network changes within 5 s. |
| FR-AND-06 | Responsive UI from the shared `ui/` frontend with mobile layouts: bottom nav, swipe actions, a large add button. |
| FR-AND-07 | Distribution: F-Droid (reproducible build, no proprietary dependencies) and Google Play. Play distribution depends on the store's policy review (section 22). |

---

## 17. iOS

| ID | Requirement |
|---|---|
| FR-IOS-01 | Transfers run while the app is in the foreground. When the app goes to the background, it requests extra time (`beginBackgroundTask`), saves resume data and pauses cleanly before iOS suspends it. |
| FR-IOS-02 | The UI clearly explains that downloads pause in the background. A "Keep screen awake while downloading" option is available. |
| FR-IOS-03 | Files are saved in the app's Documents folder and are visible in the Files app (`UIFileSharingEnabled`, `LSSupportsOpeningDocumentsInPlace`). |
| FR-IOS-04 | Handles `magnet:` URLs and `.torrent` document types. |
| FR-IOS-05 | Distribution: TestFlight first; AltStore and EU alternative marketplaces as fallback; App Store submission is best effort. |
| FR-IOS-06 | Optional mode as a remote control: the iOS app can connect to a home daemon's web UI API (section 9) instead of running torrents locally. This mode avoids the background limits completely. |

---

## 18. Security

### 18.1 Threat model

| Asset | Threat | Mitigation |
|---|---|---|
| User files | A malicious `.torrent` with paths such as `../../.bashrc`, absolute paths, Windows reserved names (`CON`, `NUL`), or Unicode tricks | SEC-01, SEC-05 |
| Daemon process | Malformed bencode, huge metadata, decompression bombs, crafted RSS/XML | SEC-02, SEC-03, fuzzing |
| Control of the client | Other local users reach the IPC socket | SEC-04 |
| Control of the client | Network attackers reach the web UI; CSRF, DNS rebinding, brute force | Section 9.2, SEC-06 |
| Privacy | IP leaks outside a VPN | FR-PRX-02/04 |
| Host system | Command injection through the on-complete hook or player config | SEC-07 |
| Supply chain | A compromised dependency | SEC-09, SEC-10 |

### 18.2 Requirements

| ID | Requirement |
|---|---|
| SEC-01 | Every file path from torrent metadata is sanitised. Components `..`, `.`, empty names, absolute paths, drive letters, NUL and control characters are rejected or replaced. Windows reserved names and characters `<>:"/\|?*` are escaped on all platforms so torrents stay portable. The final path MUST start with the canonical save path (checked after joining). |
| SEC-02 | Size limits: `.torrent` ≤ 10 MiB; metadata from peers ≤ 10 MiB; ≤ 100,000 files per torrent; path components ≤ 255 bytes; RSS ≤ 5 MiB. Bencode nesting depth ≤ 64. |
| SEC-03 | XML parsing does not expand external entities or DTDs. `feed-rs`/`quick-xml` are configured for this, and a test proves it. |
| SEC-04 | The IPC endpoint is accessible only to the same OS user (8.1). |
| SEC-05 | File writes are limited to `allowed_roots` (default: download dir, incomplete dir, category paths, watch dir). `move`, add with `--save-path`, and web UI requests that point elsewhere fail with `permission-denied` unless the root is added in config **from the local machine** (not through the web UI). |
| SEC-06 | The web UI follows 9.1–9.2: localhost by default, a password is required for remote access, TLS, CSRF protection, Host/Origin checks, rate limiting. Security headers: `Content-Security-Policy: default-src 'self'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`. |
| SEC-07 | External commands (on-complete, scanner, player) run as an argv array, never through a shell. Placeholders are substituted per argument, so a torrent name cannot inject extra arguments. These settings can be changed only from local config or IPC, never through the web UI API. |
| SEC-08 | Secrets (proxy password, web UI hash, tokens) are never logged or returned by `config get`. The config file is created with mode 0600 on Unix. |
| SEC-09 | `cargo audit` and `cargo deny` (advisories, licenses, bans, sources) run in CI on every PR and daily on `main`. Dependabot or Renovate opens weekly update PRs. |
| SEC-10 | Release builds are reproducible where possible, use `--locked`, and ship an SBOM (CycloneDX via `cargo-cyclonedx`), SHA-256 checksums and signatures (22.3). |
| SEC-11 | Fuzz targets (`cargo-fuzz`): bencode decoder, magnet parser, torrent metadata/path sanitiser, RSS parser, IP filter parser, slash-command parser, config parser. Each runs for 10 minutes per night in CI; crashes become regression tests. |
| SEC-12 | `SECURITY.md` describes private reporting through GitHub Security Advisories, a 90-day disclosure window, and supported versions. |
| SEC-13 | `unsafe` code is forbidden in Bark crates (`#![forbid(unsafe_code)]`), except in clearly marked platform modules that need it. Each such block has a `// SAFETY:` comment and is reviewed. |
| SEC-14 | A security review before v1.0 (M7) covers the threat model above, the web UI and every [VERIFY-M1] decision. |

### 18.3 Secret storage

v1.0 stores secrets in the 0600 config file. An optional `keyring` feature (Could) stores the proxy password in the OS keychain (Secret Service, macOS Keychain, Windows Credential Manager).

---

## 19. Privacy

| ID | Requirement |
|---|---|
| PRV-01 | No telemetry, analytics or crash upload of any kind. |
| PRV-02 | No network connections except those the user's torrents, feeds, filter list URL, explicit commands (for example `doctor --network`) or opted-in update checks require. |
| PRV-03 | Update checks are opt-in, asked once at first start of the GUI. The CLI never checks for updates. |
| PRV-04 | The peer client ID and user agent use the generic `BarkTorrent/<version>` and contain no machine-specific data. |
| PRV-05 | `bark doctor --bundle` redacts IP addresses, info hashes, file names and paths under the home directory unless `--no-redact` is passed. |
| PRV-06 | Uninstalling deletes no user data, but `bark daemon uninstall --purge` explains and removes config, state, logs and cache after confirmation. |

---

## 20. Logging and Diagnostics

### 20.1 Logging

- `tracing` + `tracing-subscriber`. The daemon logs to a file (`tracing-appender`, daily rotation, `max_files` kept) and, with `bark daemon run`, also to stderr. The format is human-readable by default and JSON with `log.format = "json"`.
- The filter comes from `BARK_LOG` (for example `bark_core=debug,librqbit=info`) or `[log] level`.
- Clients (CLI/TUI) log only with `-v` and never write to the terminal while the TUI is active. TUI logs go to `tui.log`.
- Secrets are redacted (SEC-08). Peer IPs are logged only at `debug` level.

### 20.2 Daemon status

`bark daemon status` shows version, pid, uptime, socket path, data dir, number of torrents, listening port and whether it is reachable (UPnP status), web UI URL, engine capabilities.

### 20.3 `bark doctor`

Checks, each reported as ✔/⚠/✖ with a hint:

- Config is valid; directories exist and are writable; free disk space.
- Daemon reachable and protocol versions compatible.
- Listening port open on the local interfaces; UPnP mapping result.
- DHT node count after 30 s.
- Terminal: colour depth detected, Unicode support, size.
- Bound interface present (if configured); proxy reachable.
- Optional `--network`: public IP check (asks for confirmation, PRV-02).
- `--bundle file.zip`: config (secrets removed), last 2 log files, doctor output, version info. Redacted as in PRV-05.

---

## 21. Testing Strategy and CI

### 21.1 Test levels

| Level | Tooling | Scope |
|---|---|---|
| Unit | `cargo test`, `proptest` | Rate parsing, selectors, scheduler `mode_at`, RSS rule matching and episode parsing, IP filter, path sanitiser, config validation, queue manager logic, state machines |
| Engine adapter | A `FakeEngine` that implements `Engine` | Session logic without network: queueing, goals, restart reconciliation, events |
| Snapshot (TUI) | ratatui `TestBackend` + `insta` | Every screen at 60×15, 80×24, 120×40, 200×60, in truecolor, 16 colours and mono; dialogs; empty, error and disconnected states |
| CLI | `assert_cmd`, `predicates`, `insta` | Every command: text and `--json` output, exit codes, TTY vs pipe behaviour, confirmation prompts |
| IPC / REST contract | `bark-proto` round-trip tests, `reqwest` against a test daemon | Every method and endpoint, auth, CSRF, error mapping. JSON schemas checked against Appendix D. |
| Integration | Local tracker (`opentracker` in a container, or a Rust test tracker) + a seeding librqbit instance on localhost | Real end-to-end download of generated test content (random data, 3 files, about 50 MiB) without the public internet. Covers magnet, file, pause/resume, recheck, sequential, streaming with Range, limits (±10%), restart persistence. |
| Optional public test | Scheduled weekly job (not per-PR) | Download a small, legal, public torrent (for example a Debian netinst ISO checksum file or a public-domain film), as the plan suggests. A failure here alerts but does not block. |
| Fuzz | `cargo-fuzz` | SEC-11 |
| Soak and performance | Custom harness | NFR-02/03/07/09/14: memory, CPU, frame time with 5,000 synthetic torrents (FakeEngine), 72 h soak before every release |
| GUI | Vitest (components), Playwright (web UI and Tauri webdriver) | Main flows: add, pause, remove, settings |
| Mobile | Instrumented Android tests on an emulator; manual iOS checklist | Service lifecycle, intents, permissions |

### 21.2 CI pipelines (GitHub Actions)

| Workflow | Trigger | Jobs |
|---|---|---|
| `ci.yml` | PR, push to main | fmt, clippy (`-D warnings`), test (Linux, macOS, Windows; stable + MSRV), snapshot tests, integration tests (Linux), `cargo deny`, `cargo audit`, size check (fails if the binary is > 15 MB), doc build |
| `fuzz.yml` | Nightly | 10 min per fuzz target |
| `bench.yml` | Nightly + release | NFR performance benchmarks; compares against the stored baseline and comments on regressions > 10% |
| `release.yml` | Tag `v*` | Build every target (22.1), sign, notarise, SBOM, checksums, GitHub Release draft |
| `gui.yml` | PR touching `ui/`, `src-tauri/`, `webui-frontend/` | Frontend lint, type-check, unit tests, Tauri build for 3 OSes |
| `mobile.yml` | Nightly, release | Android APK/AAB build + emulator tests; iOS build (macOS runner) |

### 21.3 Coverage and quality gates

- `cargo llvm-cov`. A PR may not lower `bark-core` coverage by more than 0.5%.
- Every bug fix includes a regression test.
- Snapshot changes need explicit review (`cargo insta review`).

### 21.4 Test fixtures

`tests/fixtures/` holds generated torrents (single file, multi-file, nested folders, unicode names, malicious paths, v2 if supported), sample RSS/Atom feeds (including malformed ones and an XXE attempt), IP filter files in each format, and config files (valid, invalid, old schema versions).

### 21.5 Manual release checklist

Before each release, a person runs the TUI on the terminal matrix (NFR-17), checks the GUI on all three OSes and Android, and confirms that the banner and colours look right.

---

## 22. Packaging, Release and Updates

### 22.1 Build targets

| Target | Artifact |
|---|---|
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | `.tar.gz`, `.deb`, `.rpm` |
| `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl` | Static `.tar.gz` (for any distro, Docker, NAS) |
| `x86_64-apple-darwin`, `aarch64-apple-darwin` | Universal `.tar.gz`; Homebrew formula |
| `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc` | `.zip`, MSI (WiX), winget and Scoop manifests |
| Docker | `ghcr.io/<org>/bark` (distroless/static, runs `bark daemon run`, web UI on 8960, volumes for config and downloads) |
| Desktop GUI | `.msi`/`.exe` (NSIS), `.dmg`, `.AppImage`, `.deb`, `.rpm`, Flatpak |
| Android | `.apk` (F-Droid, GitHub), `.aab` (Play) |
| iOS | `.ipa` (TestFlight, AltStore) |

Release profile: `lto = "fat"`, `codegen-units = 1`, `panic = "abort"` for the CLI binary (with the panic hook restoring the terminal first), `strip = true`, `opt-level = 3`.

### 22.2 Channels

GitHub Releases, `cargo install bark-torrent --locked` (crate name to be checked on crates.io; see 25.2), Homebrew tap, AUR (`bark-torrent`, `bark-torrent-bin`), winget, Scoop, Flatpak (Flathub), AppImage, F-Droid, Play Store, TestFlight/AltStore, Docker image.

### 22.3 Signing and integrity

- Every release has `SHA256SUMS`, signed with minisign (or Sigstore cosign keyless signing via GitHub OIDC). The public key is in the README.
- macOS binaries and app: Developer ID signed and notarised.
- Windows: Authenticode signing (via a certificate or a service such as SignPath for open-source projects).
- Android: release keystore held in GitHub encrypted secrets; F-Droid builds and signs itself.
- GitHub artifact attestations (build provenance) for every binary.

### 22.4 Versioning

- Semantic versioning. The IPC `protocol` number and REST `/api/v1` are versioned separately from the app.
- Breaking config changes are handled by `schema_version` migrations (11.3), never silently.
- `CHANGELOG.md` follows Keep a Changelog. Release notes are generated with `git-cliff` from Conventional Commits.

### 22.5 Updates

- CLI/TUI: update through the package manager the user installed with. `bark --version` mentions how to update. There is no built-in self-updater (PRV-03).
- GUI: Tauri updater, opt-in, using signed update manifests from GitHub Releases.

---

## 23. Documentation, Localization and Community

### 23.1 Documentation

| Document | Content |
|---|---|
| `README.md` | Logo, one-paragraph pitch, screenshot/asciinema of the TUI, install commands per channel, quick start, links. |
| User guide (mdBook in `docs/`, published to GitHub Pages) | Install, first run, CLI reference (generated from clap with `clap_mangen` and `clap-markdown`), TUI guide, configuration reference (generated from the config schema), web UI setup with TLS, VPN binding guide, RSS rule cookbook, streaming, FAQ, troubleshooting with `bark doctor`. |
| Man pages | `bark(1)` and one page per subcommand, generated and shipped in packages. |
| `CONTRIBUTING.md` | Dev setup, architecture overview (section 5), coding standards, how to run each test level, snapshot review, commit style. |
| `docs/architecture.md` | Section 5–8 kept up to date as the system changes. |
| Legal use notice | In the README, docs and app "About": BitTorrent is a legitimate protocol; use Bark for content you have the right to download (Linux ISOs, open media, public-domain works). |

### 23.2 Localization

- Fluent (`fluent` / `i18n-embed`) for the CLI/TUI. The GUI uses the same `.ftl` files through a small JS loader.
- English is the source language. Translations are contributed through Weblate or GitHub PRs. Language is detected from `LANG`/`LC_MESSAGES` or the OS, and can be set with `general.language`.
- Machine-readable output (`--json`, error codes) is never translated.

### 23.3 Community and governance

- Issue templates: bug report (asks for `bark doctor` output), feature request, engine capability gap.
- PR template with a checklist: tests, docs, changelog entry, snapshots reviewed.
- `CODE_OF_CONDUCT.md` (Contributor Covenant 2.1).
- Labels: `good first issue`, `help wanted`, `area/*`, `platform/*`.
- Every contribution is licensed under `MIT OR Apache-2.0` (inbound = outbound). The Apache-2.0 contribution clause is stated in CONTRIBUTING.md. No CLA.
- Themes and translations are a main community contribution path (`assets/themes/*.toml`).

---

## 24. Milestones and Exit Criteria

Timelines follow the plan (solo, part-time) and are rough guides.

| Milestone | Scope (requirement IDs) | Exit criteria (all must pass) |
|---|---|---|
| **M0 Setup** (1–2 weeks) | Workspace and crates (5.2), `LICENSE-MIT` + `LICENSE-APACHE`, README, CONTRIBUTING, SECURITY, CI `ci.yml` with fmt/clippy/test/deny/audit, branding assets in `assets/branding/`. Create the missing `bark_torrent_icon.svg` and `bark_torrent_logo.svg` (only the dog illustration, the ASCII dog and an emblem SVG exist now); outline the logo wordmark text. | `bark --version` runs on 3 OSes in CI. CI is green. `cargo deny check` passes. |
| **M1 Engine + CLI** (2–3 weeks; +1 week spike) | Engine spike and capability matrix (5.6). Core Session/Engine API (6), daemon + IPC (5.1, 8), persistence (10), config (11), CLI commands in 12.2 except phase 3 ones, `--json`, exit codes, completions. FR-ADD-01..06, FR-LIFE-01..08, 11, FR-FILE-01..03, FR-LIM-01..03, 05, FR-NET-01..09 (as available), FR-INT-04. | A magnet downloads end to end from `bark add --wait` in the CI integration test. `kill -9` + restart restores all torrents. Every [VERIFY-M1] item has a recorded decision. CLI snapshot and contract tests pass. |
| **M2 TUI** (3–4 weeks) | Section 13 completely, FR-ORG-01..04, FR-LIFE-09/10, events with snapshot + delta (7). | Snapshot tests for every screen and size. NFR-06 and NFR-07 met in the bench job. Terminal restored after a forced panic (test). The manual terminal matrix passes. The developer uses it daily for 2 weeks with no blocking bugs. |
| **M3 Premium** (4–6 weeks) | Section 14 (streaming, scheduler, RSS, IP filter, proxy/interface binding, torrent creation), web UI and REST (9), watch folder FR-ADD-07, FR-INT-01/02, FR-LIM-04, categories FR-ORG-02. | Each FR-STR/SCH/RSS/IPF/PRX/WEB/MK acceptance test passes. Kill-switch test with a dummy interface (Linux network namespace) passes. Web UI passes an OWASP ZAP baseline scan with no high findings. |
| **M4 Desktop GUI** (3–4 weeks) | Section 15, FR-INT-03, FR-INT-05 (Could). | Signed installers for Windows, macOS and Linux. Daemon coexistence works (15.3). Playwright main flows pass. Size budget (15.4) met. |
| **M5 Android** (3–4 weeks) | Section 16. | A 2 GiB download completes with the screen off on a real device (Android 14). Magnet intent works. F-Droid metadata ready. |
| **M6 iOS** (3–5 weeks) | Section 17. | TestFlight or AltStore build installs. Background pause and resume tested. Remote-control mode works against a home daemon. |
| **M7 Polish and release** | Themes, localization (23.2), docs (23.1), packaging on every channel (22), security review SEC-14, 72 h soak NFR-14, final NFR benchmark pass. | All Must requirements pass. No open P0/P1 bugs. Security review findings are fixed or accepted in writing. v1.0.0 tagged and published. |

### 24.1 Definition of done (every feature)

- Code, tests at the right levels (21.1), docs updated, changelog entry.
- Available in the CLI with `--json` and in the TUI (and later in the GUI and web UI) through the same core call.
- Errors have codes and hints.
- No new clippy warnings. Size and performance budgets still met.

---

## 25. Risks and Open Questions

### 25.1 Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| librqbit lacks encryption, uTP, proxy, bind or filter hooks | Medium–high | High | Spike in M1 (5.6), upstream contributions, `Engine` trait allows a libtorrent fallback. |
| librqbit API changes between releases | Medium | Medium | Pin the version, keep all engine calls in one adapter module, contract tests against `FakeEngine`. |
| Android SAF storage does not fit the engine's file I/O | High | Medium | Default to app-specific storage; investigate a storage abstraction in the engine or copying after completion. |
| iOS App Store rejection | High | Medium | TestFlight, AltStore, EU marketplaces, remote-control mode (FR-IOS-06). |
| Play Store policy action against torrent clients | Medium | Medium | F-Droid and GitHub APK as primary channels; clear legal-use listing text. |
| TUI rendering varies across terminals | Medium | Low | Snapshot tests, manual matrix, ASCII and mono fallbacks. |
| Solo-developer bandwidth | High | High | Strict phase order, Must-first, community-friendly issues, cut "Could" items first. |
| Name/trademark conflict for "Bark Torrent" | Low–medium | High | Search GitHub, app stores, WIPO, crates.io and package registries before the first public release (plan §3). |
| Code-signing cost (Windows, macOS) | Medium | Low | Open-source signing programmes (for example SignPath); unsigned builds with checksums as a fallback. |

### 25.2 Open questions

1. GitHub organization and crate name: is `bark-torrent` available on crates.io and as a GitHub org? Is `bark` available as a binary name in Homebrew, AUR and distro repos (possible conflicts with existing packages)?
2. Default web UI port 8960: check that it does not clash with well-known services.
3. Whether v2/hybrid torrent support is required for v1.0 (depends on the engine; see 5.6).
4. Whether to provide the optional OS keychain storage (18.3) in v1.0 or later.
5. Choice of signing method: minisign or Sigstore cosign.
6. Whether the built-in media player (FR-GUI-09) and the antivirus hook (FR-INT-05) stay in v1.0 or move to v1.x.

---

## Appendix A: Palette and Theme Tokens

Brand palette (from the plan):

| Name | Hex |
|---|---|
| Navy | `#14203A` |
| Orange | `#EE8A2B` |
| Cream | `#FFE0B8` |
| Dark orange | `#C4601A` |
| Mascot red-orange | `#FE3C00` |
| Mascot navy | `#0B1F3A` |

TUI theme tokens for the `bark` theme:

| Token | Truecolor | 256-colour | 16-colour | Mono |
|---|---|---|---|---|
| `accent` (progress fill, prompt `>`, links) | `#EE8A2B` | 208 | Yellow (bright) | Bold |
| `accent_dim` (progress empty, secondary) | `#C4601A` | 166 | Yellow | Dim |
| `highlight` (selection background) | `#EE8A2B` bg, `#14203A` fg | 208 bg / 17 fg | Yellow bg / Black fg | Reverse |
| `soft` (banner tagline, hints) | `#FFE0B8` | 223 | White | Dim |
| `text` | Terminal default | Default | Default | Default |
| `muted` | `#8A93A6` | 245 | Bright black | Dim |
| `success` | `#6CC24A` | 113 | Green | Bold `✔` |
| `warning` | `#F2C14E` | 221 | Yellow | Bold `⚠` |
| `error` | `#FE3C00` | 202 | Red | Bold `✖` |
| `border` | `#3A4A6B` | 60 | Blue | Default |

`bark-light` swaps `soft` for `#14203A` (navy text) and uses `#C4601A` as the accent so it has enough contrast on a light background. Custom themes are TOML files with the same token names.

## Appendix B: Banner and Splash

Standard banner (5 rows; used when the terminal has at least 30 rows and 60 columns):

```
  / \__
 (    @\___      Bark Torrent v1.0.0
 /         O     open-source torrent client
/   (_____/      ~/Downloads
/_____/   U
```

- Line 2 (name and version) uses `accent` + bold. Lines 3–4 use `soft`. The dog uses `accent_dim`.
- The download folder shows the configured `download_dir` with the home directory shortened to `~`.

Splash (`bark --splash`, and the first run if `splash_on_first_run = true`):

- Shows the large ASCII dog from `assets/branding/bark_torrent_dog_ascii.txt` (47 rows × 88 columns), centred, with the name and tagline under it. It is shown for 1.5 s or until a key is pressed.
- If the terminal is smaller than 50×90, the standard banner is shown instead.
- Never shown when stdout is not a TTY.

## Appendix C: Slash Command Grammar

```ebnf
line        = command | bare_input ;
command     = "/" name { ws arg } [ ws ] ;
name        = letter { letter | "-" } ;
arg         = flag | quoted | word ;
flag        = "--" name [ "=" ( quoted | word ) ] ;
quoted      = '"' { char - '"' | '\"' } '"' | "'" { char - "'" } "'" ;
word        = ( char - ws - '"' - "'" ) { char - ws } ;
bare_input  = magnet | url | path ;          (* treated as /add *)
magnet      = "magnet:?" { char - ws } ;
url         = ( "http://" | "https://" ) { char - ws } ;
id_list     = id_item { "," id_item } ;
id_item     = number [ "-" number ] | hash_prefix ;
rate        = number [ "." digits ] [ unit ] | "unlimited" ;
unit        = ( "K" | "M" | "G" ) [ "i" ] [ "B" ] [ "/s" ] ;
```

Paths with spaces must be quoted or have the spaces escaped with backslashes (`~/My\ Files/x.torrent`). Tab completion inserts escapes automatically.

## Appendix D: JSON Output Schemas

Every `--json` output is one JSON document on stdout with a top-level `ok` field. Every successful result has `ok: true`. Errors follow 12.6. List outputs use arrays. Sizes are in bytes, rates in bytes per second, times are Unix seconds or RFC 3339 strings, and durations are in seconds.

`bark add <src> --json`:

```json
{ "ok": true, "results": [
  { "source": "magnet:?xt=urn:btih:…", "id": 4, "info_hash": "a1b2…", "name": "debian-12.iso", "duplicate": false }
]}
```

`bark list --json`:

```json
{ "ok": true, "torrents": [
  { "id": 1, "info_hash": "…", "name": "Ubuntu-24.04.iso", "state": "downloading",
    "progress": 0.64, "size": 6114245632, "downloaded": 3913117204, "uploaded": 104857600,
    "down_rate": 13002342, "up_rate": 0, "eta": 120, "ratio": 0.03,
    "peers": 31, "seeds": 27, "labels": ["linux"], "category": null,
    "queue_pos": 1, "added_at": "2026-12-07T10:12:00Z", "completed_at": null, "error": null }
]}
```

`bark info <id> --all --json`: the `list` object plus `save_path`, `piece_size`, `pieces`, `private`, `magnet`, `comment`, `created_by`, `files[] {index, path, size, progress, priority}`, `peers[] {addr, client, flags[], progress, down_rate, up_rate, source}`, `trackers[] {url, tier, status, seeders, leechers, last_announce, next_announce, message}`.

`bark stats --json`: `{ "ok": true, "stats": { "down_rate", "up_rate", "active", "downloading", "seeding", "paused", "queued", "peers", "dht_nodes", "free_disk", "alt_speed": bool, "schedule_mode", "uptime" } }`.

Bulk actions (`pause`, `resume`, `remove`, `recheck`) return `{ "ok": bool, "succeeded": [ids], "failed": [ { "id", "code", "message" } ] }`. A partial failure gives exit code 11.

These schemas are published as JSON Schema files in `docs/schemas/` and checked by the contract tests (21.1). Fields can be added in minor releases; removing or renaming a field needs a major release.

## Appendix E: Traceability to the Project Plan

| Plan item | Spec reference |
|---|---|
| Vision: terminal-first, Claude Code-style | 5.1, 12, 13 |
| Small install, low memory | NFR-01..04, 15.4 |
| Premium features free, no ads/telemetry | 14, PRV-01..04 |
| One shared Rust core | 5.2, 5.3, 6, NFR-26 |
| Branding, palette, banner, ASCII splash | Appendix A, Appendix B, 13.8, M0 |
| Feature: magnet and .torrent | FR-ADD-01, 02 |
| Feature: download, pause, resume, remove, seed | FR-LIFE-01..03 |
| Feature: speed and connection limits | FR-LIM-01..03 |
| Feature: file selection | FR-FILE-01..03 |
| Feature: DHT, PEX, trackers, encryption | FR-NET-01..05, 5.6 |
| Feature: interactive TUI with live progress | 13, 7 |
| Feature: slash commands, history, tab completion | 13.5, 13.6, Appendix C |
| Feature: no ads, no bundled software | PRV-01, 22 |
| Feature: sequential download, streaming | 14.1 |
| Feature: bandwidth scheduler | 14.2 |
| Feature: RSS with auto-download | 14.3 |
| Feature: remote web UI | 9 |
| Feature: IP filtering, proxy, VPN binding | 14.4, 14.5 |
| Feature: desktop GUI (Tauri 2) | 15 |
| Feature: built-in media player | FR-GUI-09 |
| Feature: file converter | Out of scope for v1.0 (1.2) |
| Feature: antivirus scan hook | FR-INT-05 |
| Feature: torrent creation | 14.6 |
| Feature: themes, localization | 13.8, Appendix A, 23.2 |
| CLI commands (`add`, `list`, `pause`, `resume`, `remove`, `info`, `config`) | 12.2 |
| Plan slash commands table | 13.6 |
| Plan keyboard shortcuts table | 13.7 |
| UX: non-TTY plain fallback | 12.4 |
| UX: `--json` on every command | 12.1, Appendix D |
| UX: meaningful exit codes | 12.5 |
| UX: config in standard dir + env overrides | 10.1, 11.1 |
| UX: shell completions | FR-INT-04 |
| UX: `NO_COLOR` and colour capability | 12.4, 13.8 |
| UX: resize handling and terminal restore | 13.2, 13.10 |
| Stack: librqbit, clap, ratatui, crossterm, tokio, serde/toml, directories, indicatif, axum, Tauri 2 | 5, 6, 9, 11, 12, 13, 15 |
| Stack: prompt input (tui-textarea or reedline) | 13 (tui-textarea) |
| Stack: React or Svelte | 5.2 (Svelte + TypeScript) |
| Architecture: core, cli, webui, src-tauri, ui, platform | 5.2 (adds `bark-proto`, `bark-daemon`) |
| Data flow: one event stream for all UIs | 7 |
| Platform notes: Android foreground service, iOS limits | 16, 17 |
| Roadmap M0–M7 | 24 |
| Quality: unit, TUI snapshot, CLI, integration tests | 21 |
| Security: safe ports, input validation, sandboxed writes, cargo audit | 18 |
| Privacy: no telemetry, VPN binding, IP filter | 19, 14.4, 14.5 |
| Performance targets | 4.1 |
| Packaging channels | 22 |
| License | Front matter, 23.3 (`MIT OR Apache-2.0`) |
| Legality and trademarks | 23.1, 25.1, 25.2 |
| Immediate next steps | 24 (M0, M1) |


