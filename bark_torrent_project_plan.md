# Bark Torrent: Project Plan (v2)

Bark Torrent is a lightweight, free, open-source BitTorrent client. It starts as a Claude Code-style terminal app (CLI and TUI) and grows into a desktop app (Windows, macOS, Linux) and mobile apps (Android, iOS), all sharing one Rust core.

**What changed in v2:** the project now has a name (Bark Torrent) and a full visual identity, the CLI/TUI is built first, and the roadmap, structure and stack were rewritten around that.

---

## 1. Vision

Build Bark Torrent: a fast, lightweight, fully open-source BitTorrent client that offers everything uTorrent and BitTorrent charge for in their premium tiers (no ads, streaming, scheduling, remote control and more) at no cost, from a single shared codebase.

### Goals

- Terminal-first experience with a polished, interactive UI in the style of the Claude Code CLI.
- Small install size and low memory use compared with Electron-based clients.
- All premium-style features included for free, with no ads or telemetry.
- One shared Rust core reused by the CLI/TUI, the desktop app and the mobile apps.
- Open-source and community-driven, with a license of your choosing.
- A recognizable brand: friendly dog mascot, orange and navy palette.

### Non-goals (for v1)

- Writing the BitTorrent protocol from scratch (build on a proven engine instead).
- A built-in torrent search engine or indexing site.
- Cloud storage or paid sync services.

---

## 2. Product Strategy

The build order is deliberate: get the engine and a great terminal experience working first, because the core is shared by every later interface.

| Phase | Interface | Goal |
|---|---|---|
| 1 | CLI (scriptable commands) | Prove the engine: add, download, list, pause, remove. |
| 2 | TUI (interactive, Claude Code-style) | The main experience: live dashboard, prompt, slash commands. |
| 3 | Premium features | Streaming, scheduler, RSS, IP filter, VPN bind, web UI. |
| 4 | Desktop GUI (Tauri 2) | Windows, macOS and Linux app with a graphical UI. |
| 5 | Android | Foreground-service download client. |
| 6 | iOS | Best-effort client within iOS background limits. |

---

## 3. Branding and Identity

### Name

**Bark Torrent.** It is an original name. Search GitHub, app stores and trademark databases (for example WIPO) before publishing.

### Logo assets (already created)

| File | Use |
|---|---|
| bark_torrent_icon.svg | Square app icon: dog head with a download arrow on a navy tile. Favicon, store listings, desktop icon. |
| bark_torrent_logo.svg | Horizontal logo with wordmark and tagline. README header, website. |
| bark_torrent_dog_transparent.svg | Seated, barking dog illustration with a transparent background. Splash screens, docs, social. |
| bark_torrent_dog_ascii.txt | Plain-text ASCII dog (88 columns). Terminal splash screen, README. |

Notes: the wordmark in the logo SVG is live text (font stack starts with Poppins), so convert it to outlines (Inkscape: Path > Object to Path) before release. Generate desktop and mobile icon sets later with `npx tauri icon bark_torrent_icon.svg`.

### Palette

| Name | Hex | Use |
|---|---|---|
| Navy | #14203A | Text, backgrounds, logo tile |
| Orange | #EE8A2B | Accent, progress bars, links |
| Cream | #FFE0B8 | Highlights, snout, soft backgrounds |
| Dark orange | #C4601A | Ears, secondary accent |
| Mascot red-orange | #FE3C00 | Seated dog illustration |
| Mascot navy | #0B1F3A | Seated dog illustration |

The TUI theme should use the orange accent for progress and selection, with 24-bit color where the terminal supports it and graceful fallback to 256 and 16 colors.

### Small terminal banner

```
  / \__
 (    @\___      Bark Torrent v0.1.0
 /         O     open-source torrent client
/   (_____/      ~/Downloads
/_____/   U
```

The larger ASCII dog from bark_torrent_dog_ascii.txt can be shown as a first-run splash (`bark --splash`).

---

## 4. Feature Plan

| Feature | Priority | Phase | Notes |
|---|---|---|---|
| Add torrents via .torrent file and magnet link | Must (MVP) | 1 | Core functionality |
| Download, pause, resume, remove, seed | Must (MVP) | 1 | Session management |
| Speed limits (down/up) and connection limits | Must (MVP) | 1 | Global and per-torrent |
| File selection inside a torrent | Must (MVP) | 1 | Choose which files to download |
| DHT, PEX, tracker support, encryption | Must (MVP) | 1 | Provided by the engine |
| Interactive TUI with live progress | Must | 2 | Claude Code-style experience |
| Slash commands, history, tab completion | Must | 2 | In the TUI prompt |
| No ads, no bundled software | Must | all | Premium feature elsewhere |
| Sequential download and video streaming | Should | 3 | Premium feature elsewhere |
| Bandwidth scheduler (time-based limits) | Should | 3 | Night-time full speed, etc. |
| RSS feeds with auto-download rules | Should | 3 | Regex/filter matching |
| Remote web UI | Should | 3 | Control from any browser |
| IP filtering, proxy and VPN interface binding | Should | 3 | Privacy and safety |
| Desktop GUI | Should | 4 | Tauri 2 |
| Built-in media player | Could | 4 | Play while downloading |
| File converter (e.g. video formats) | Could | 4 | Premium feature elsewhere |
| Antivirus scan hook | Could | 4 | Integrate with system scanner |
| Torrent creation (make your own .torrent) | Could | 3-4 | Seed your own content |
| Themes, localization | Could | 4+ | Community contributions |

---

## 5. CLI and TUI Design

### Two modes, one binary

```
bark                       # interactive TUI (the Claude Code-style experience)
bark add <magnet|file>     # one-shot commands for scripts
bark list
bark pause <id>
bark resume <id>
bark remove <id> [--delete-files]
bark info <id>
bark config set download-dir ~/Downloads
```

The same engine calls sit behind both modes, so anything you can do in the TUI you can script.

### What the interactive UI includes

- A startup banner with the dog logo, version and current download folder.
- A persistent input box at the bottom with slash commands, history and tab completion.
- Live-updating torrent rows with progress bars, speed and ETA, plus spinners for loading states.
- A status line with totals: download and upload speed, active torrents, peers.
- Keyboard shortcuts and a details panel for the selected torrent (files, peers, trackers).
- Clear error messages and confirmations for destructive actions such as remove.

### Mockup of the interactive screen

```
  / \__
 (    @\___      Bark Torrent v0.1.0
 /         O     open-source torrent client
/   (_____/      ~/Downloads
/_____/   U

  Ubuntu-24.04.iso        [########----]  64%  12.4 MB/s  ETA 2m
  Big.Buck.Bunny.mkv      [##########--]  91%   3.1 MB/s  ETA 40s
  linux-6.8.tar.xz        seeding          up 850 KB/s  ratio 1.7

> /add magnet:?xt=urn:btih:...
--------------------------------------------------------------
 3 torrents | down 15.5 MB/s | up 850 KB/s | 42 peers   ? help
```

### Slash commands

| Command | What it does |
|---|---|
| /add <magnet or path> | Add a torrent from a magnet link or .torrent file |
| /list | Show all torrents |
| /info <id> | Show files, peers and trackers |
| /pause, /resume <id> | Pause or resume a torrent |
| /remove <id> | Remove a torrent (optionally delete files) |
| /limit down\|up <rate> | Set global speed limits |
| /schedule | Edit the bandwidth schedule |
| /rss | Manage RSS feeds and auto-download rules |
| /stream <id> | Start sequential download and open a local stream |
| /config | View or change settings |
| /help | Show commands and shortcuts |
| /quit | Exit |

### Keyboard shortcuts

| Key | Action |
|---|---|
| Up / Down | Select torrent |
| Enter | Open details panel |
| p | Pause or resume selected torrent |
| d | Remove selected torrent |
| a | Add torrent |
| / | Focus the command prompt |
| ? | Help |
| q or Ctrl+C | Quit |

### UX details worth getting right

- Detect when output is not a terminal (piped or in CI) and fall back to plain text.
- A `--json` flag on every command for scripting.
- Meaningful exit codes.
- Config file in the standard config directory, with environment variable overrides.
- Shell completions for bash, zsh and fish.
- Respect the NO_COLOR environment variable and terminal color capability.
- Handle terminal resizing and restore the terminal cleanly on exit or crash.

---

## 6. Technology Stack

The central decision is to build on an existing torrent engine rather than implement the protocol manually. This gives working DHT, magnet links, peer exchange, encryption and uTP from day one.

| Layer | Choice | Why |
|---|---|---|
| Torrent engine | librqbit (Rust) | Lightweight, modern, easy to embed. libtorrent via bindings is the fallback if more features are needed. |
| Core language | Rust | Memory safety, speed, small binaries, great mobile support. |
| CLI parsing | clap | Subcommands, help text, shell completions. |
| TUI rendering | ratatui + crossterm | Full-screen layouts, live redraw, cross-platform terminal handling. |
| Prompt input | tui-textarea or reedline | History, editing, completion for the command box. |
| Plain-mode progress | indicatif | Progress bars when not in the full TUI. |
| Async runtime | tokio | Concurrency for engine events and UI updates. |
| Config and storage | serde + toml, directories | Settings file in the right place on each OS. |
| Desktop and mobile shell | Tauri 2 | One codebase for Windows, macOS, Linux, Android and iOS (phases 4-6). |
| Frontend (GUI) | React or Svelte + TypeScript | Responsive UI that works from phone to desktop. |
| Remote web UI | axum (Rust) | Reuses the same core to serve a browser interface. |
| CI/CD | GitHub Actions | Automated builds for all targets. |

### Engine options considered

| Engine | Language | Strengths | Trade-offs |
|---|---|---|---|
| libtorrent | C++ | Most complete; used by qBittorrent and Deluge | Heavier; FFI needed from Rust |
| librqbit | Rust | Lightweight, native Rust, easy embedding | Younger; fewer advanced features |
| anacrolix/torrent | Go | Great streaming support, simple API | Different language from the app shell |

**Alternatives considered for the TUI:** Ink (React for terminals, which Claude Code itself uses) would work but needs a bridge to the Rust core. Bubble Tea (Go) is excellent but would split the codebase. Staying in Rust with ratatui keeps everything in one language.

---

## 7. Architecture

The torrent logic lives in a UI-free Rust core. Every interface is a thin shell around it, which keeps the engine testable and reusable.

- **core** crate: engine wrapper, session management, config, scheduler, RSS, streaming, filtering. No UI dependency.
- **cli** crate: the `bark` binary. Contains the command parser, plain-text output and the TUI module.
- **webui** crate: optional axum server exposing the core over HTTP for remote control.
- **src-tauri**: Tauri shell for desktop and mobile (phase 4 onward), with an IPC command layer that calls the core.
- **ui**: web frontend for the Tauri apps.
- **platform** modules: isolate Android and iOS quirks so they never leak into the engine.

### Data flow

```
bark CLI / TUI (ratatui)          Tauri GUI (React/Svelte)       Remote browser
        |                                  |                            |
        |                                  | typed IPC calls            |
        v                                  v                            v
      core crate  <------------------------+----------------------  webui crate (axum)
        |
        v
  librqbit engine  --->  peers / DHT / trackers
```

The core publishes engine events (progress, peer counts, errors) on a channel. The TUI, the GUI and the web UI all subscribe to the same stream, so they always show the same state.

---

## 8. Project Structure

```
bark-torrent/
|-- Cargo.toml              # workspace root
|-- assets/
|   `-- branding/           # logo SVGs, ASCII dog, palette notes
|-- crates/
|   |-- core/               # all torrent logic, no UI
|   |   `-- src/
|   |       |-- engine.rs       # wraps librqbit
|   |       |-- session.rs      # add/pause/remove torrents
|   |       |-- events.rs       # progress and status event stream
|   |       |-- config.rs       # limits, ports, paths
|   |       |-- scheduler.rs    # bandwidth schedule
|   |       |-- rss.rs          # RSS auto-download
|   |       |-- streaming.rs    # sequential + local stream server
|   |       `-- filter.rs       # IP filter, proxy/VPN bind
|   |-- cli/                # the `bark` binary
|   |   `-- src/
|   |       |-- main.rs         # entry point
|   |       |-- commands.rs     # clap subcommands (add, list, pause...)
|   |       |-- output.rs       # plain text and --json output
|   |       `-- tui/
|   |           |-- app.rs          # state and event loop
|   |           |-- banner.rs       # startup banner / splash
|   |           |-- torrent_list.rs # live rows with progress bars
|   |           |-- details.rs      # files, peers, trackers panel
|   |           |-- prompt.rs       # input box, history, slash commands
|   |           |-- status_bar.rs   # totals line
|   |           `-- theme.rs        # orange/navy palette, color fallback
|   `-- webui/              # optional remote web UI (axum)
|-- src-tauri/              # Tauri 2 shell (phase 4+)
|   |-- src/
|   |   |-- lib.rs
|   |   |-- commands.rs     # IPC bridge to core
|   |   `-- platform/
|   |       |-- android.rs  # foreground service hooks
|   |       `-- ios.rs      # background limits handling
|   |-- gen/android/        # generated
|   |-- gen/apple/          # generated
|   `-- tauri.conf.json
|-- ui/                     # React or Svelte frontend (phase 4+)
|   `-- src/
|       |-- components/
|       |-- pages/
|       |-- store/
|       `-- lib/ipc.ts
|-- .github/workflows/      # CI builds for all targets
|-- LICENSE
`-- README.md
```

### Why it is split this way

- **core** has no UI dependency, so it is tested from the command line and reused by every interface.
- **cli** owns both the scriptable commands and the TUI, so there is a single `bark` binary to install.
- **webui** reuses the same core for remote control from a browser.
- Platform quirks (Android service, iOS suspension) stay isolated in **platform/**.

---

## 9. Platform Notes and Caveats

| Platform | Difficulty | Key considerations |
|---|---|---|
| Linux / macOS / Windows terminal | Easy | The TUI works in any modern terminal. Test on Windows Terminal, iTerm2, GNOME Terminal and common Linux terminals. |
| Desktop GUI | Easy | System tray, autostart, file associations for .torrent and magnet: links. |
| Android | Moderate | Use a foreground service with a persistent notification so downloads and seeding continue in the background. Handle storage permissions (scoped storage) and battery optimization settings. |
| iOS | Hard | iOS suspends apps in the background within minutes, so long downloads and seeding will stall when the app is not open. App Store review has historically been unfriendly to torrent clients, so plan backup distribution: TestFlight, sideloading (e.g. AltStore) or EU alternative marketplaces. |

**Recommended order:** terminal first (CLI then TUI), then desktop GUI, then Android, then iOS.

---

## 10. Milestone Roadmap

Timelines are rough guides for a solo developer working part-time and will vary with available hours.

| Milestone | Scope | Done when |
|---|---|---|
| **M0 - Setup** (1-2 weeks) | Cargo workspace, crates skeleton, CI, license, README, branding assets in the repo. | `bark --version` runs; CI builds green. |
| **M1 - Engine + CLI** (2-3 weeks) | core crate wraps librqbit; clap commands: add, list, pause, resume, remove, info, config. Plain and --json output. | A real torrent downloads end to end from the command line. |
| **M2 - TUI** (3-4 weeks) | Banner, live torrent list with progress bars, prompt with slash commands, history and completion, details panel, status line, theme. | Daily-usable, Claude Code-style terminal client. |
| **M3 - Premium features** (4-6 weeks) | Sequential download and streaming, scheduler, RSS rules, IP filter, proxy/VPN bind, remote web UI. | Feature parity with premium uTorrent tiers. |
| **M4 - Desktop GUI** (3-4 weeks) | Tauri 2 app reusing the core: torrent list, add dialog, settings, tray. | Installable desktop app on Windows, macOS and Linux. |
| **M5 - Android** (3-4 weeks) | Responsive UI, foreground service, permissions, notifications, magnet link intent handling. | Stable APK / Play Store or F-Droid build. |
| **M6 - iOS** (3-5 weeks) | iOS build, background-limit handling, distribution route. | TestFlight or sideload build working. |
| **M7 - Polish and release** | Themes, localization, packaging, docs, security review, v1.0 release. | Public v1.0 on GitHub. |

---

## 11. Quality, Security and Testing

- **Unit tests** in the core crate for session, scheduler, RSS and filtering logic.
- **TUI tests** using ratatui's test backend and snapshot tests, so layout regressions are caught automatically.
- **CLI tests** that run the `bark` binary and check output and exit codes.
- **Integration tests** that download a known legal test torrent in CI.
- **Security:** bind listening ports safely, validate all .torrent and RSS input, sandbox file writes to chosen directories, keep dependencies updated (`cargo audit`).
- **Privacy:** no telemetry by default; optional VPN/interface binding and IP filter lists.
- **Performance targets:** small binary, low idle memory, fast startup, smooth TUI with thousands of torrents.

---

## 12. Packaging and Distribution

| Channel | Notes |
|---|---|
| GitHub Releases | Prebuilt binaries for Linux, macOS and Windows from CI. |
| cargo install | Easiest path for Rust users. |
| Homebrew | Tap for macOS and Linux. |
| Arch User Repository (AUR) | Package for Arch-based distros. |
| winget / Scoop | Windows package managers. |
| Flatpak / AppImage | Desktop GUI on Linux (phase 4+). |
| F-Droid / Play Store | Android (phase 5). |
| TestFlight / AltStore | iOS (phase 6). |

---

## 13. Open Source and Legal

- **License:** GPL-3.0 keeps all derivatives open; MIT or Apache-2.0 allows broader reuse. Check the license of the engine you embed, since it can constrain your choice.
- **Legality:** BitTorrent is a legitimate protocol and clients like qBittorrent and Transmission are widely distributed. Downloading or sharing copyrighted material without permission is illegal in many places, so the project should promote legal use (Linux ISOs, open media, public-domain content) in its documentation.
- **Trademarks:** do not use the names or logos of uTorrent or BitTorrent. Bark Torrent is an original name; check that it is not already trademarked.
- **Brand assets:** the logos were created for this project. If you use AI logo or image tools for further variants, check their terms before publishing.
- **App stores:** review each store's content policy and be ready with a clear description of the app as a general-purpose, legal file-transfer client.

---

## 14. Immediate Next Steps

1. Choose a license (the name is decided: Bark Torrent).
2. Create the Cargo workspace with the `core` and `cli` crates, and copy the branding assets into `assets/branding/`.
3. Build M1: add a magnet link with librqbit and download it from `bark add`.
4. Sketch the TUI layout (banner, list, prompt, status line) and build the first live-updating screen.
5. Set up the GitHub repository, issue templates and CI.
