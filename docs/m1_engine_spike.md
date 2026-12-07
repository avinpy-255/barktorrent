# M1 Engine Capability Spike (`librqbit` v9.1.0)

Date: 2026-12-07
Engine crate evaluated: `librqbit` `9.1.0` (`Apache-2.0`)

## Capability Matrix (§5.6 `[VERIFY-M1]`)

| Capability | Req ID | Supported in `librqbit 9.1.0` | Notes / Decision |
|---|---|---|---|
| Magnet + metadata fetch | FR-ADD-01 | **Yes** | `Session::add_torrent(AddTorrent::from_url(...), opts)` resolves metadata via peers/DHT/trackers. |
| DHT | FR-NET-01 | **Yes** | `SessionOptions::dht: Option<DhtSessionConfig>`, with persistent routing table support. |
| HTTP/UDP trackers | FR-NET-03 | **Yes** | Built-in `TrackerComms` + `UdpTrackerClient`. |
| PEX (BEP 11) | FR-NET-02 | **Yes** | Built-in `ut_pex` in `torrent_state::live`; automatically disabled for `private` torrents. |
| MSE/PE encryption | FR-NET-05 | **No** | Not present in `librqbit 9.1.0`. `EngineCapabilities::mse_encryption = false`; documented as a known gap (candidate for upstream contribution or M3 evaluation). |
| uTP (BEP 29) | FR-NET-06 | **Yes** | `ListenerMode::TcpAndUtp` + `librqbit_utp::UtpSocketUdp`. Must be enabled explicitly since `ListenerOptions::default()` uses `TcpOnly`. |
| Global rate limits | FR-LIM-01 | **Yes** | `Session::ratelimits` (`Limits`) supports runtime `set_download_bps` / `set_upload_bps`. |
| Per-torrent rate limits | FR-LIM-02 | **Partial** | `AddTorrentOptions::ratelimits` sets limits at add time; `TorrentStateLive::ratelimits` is crate-private in `9.1.0`, so runtime per-torrent limit changes are stored in `bark.db` and applied on restart/re-add until exposed upstream. |
| File selection | FR-FILE-02 | **Yes** | `AddTorrentOptions::only_files` and `Session::update_only_files`. |
| File priority levels | FR-FILE-03 | **Partial** | Engine supports on/off (`only_files`). Per spec §3.3, `bark-core` stores priority (`skip`/`low`/`normal`/`high`) and maps `skip` to deselected. |
| Sequential / streaming | FR-STR | **Yes** | `ManagedTorrentHandle::stream(file_id)` returns `FileStream` (`AsyncRead + AsyncSeek`) with 32 MiB read-ahead window. |
| UPnP port forwarding | FR-NET-07 | **Yes** | `ListenerOptions::enable_upnp_port_forwarding`. |
| Interface / device bind | FR-PRX-03 | **Yes** | `SessionOptions::bind_device_name` binds TCP, uTP, DHT, trackers, and LSD (`SO_BINDTODEVICE` on Linux, `IP_BOUND_IF` on macOS). |
| SOCKS5 proxy for peers | FR-PRX-01 | **Yes** | `ConnectionOptions::proxy_url` supports `socks5://` and `socks5h://` with optional username/password. |
| IP filter hook | FR-IPF | **Partial** | `SessionOptions::blocklist_url` / `allowlist_url` loads eMule `.dat`, PeerGuardian `.p2p`, CIDR, and gzip lists at session init. Runtime hot-swap requires restart or upstream hook. |
| Persistence / fast resume | FR-LIFE-08 | **Yes** | `SessionOptions::fastresume` + `SessionPersistenceConfig::Json { folder }`. |
| BitTorrent v2 / hybrid | FR-ADD-08 | **No** | `librqbit-core` parses v1 (`ValidatedTorrentMetaV1Info`) only. Documented as v1-only for v1.0. |
| LSD (BEP 14) | FR-NET-04 | **Yes** | `librqbit-lsd` built in, controlled via `SessionOptions::disable_local_service_discovery`, disabled on private torrents. |
| Private torrent flag (BEP 27) | FR-NET-09 | **Yes** | `librqbit` disables DHT, PEX, and LSD when `info.private == true`. |

## Decision (§5.6 Decision Rule)

Only one **Must** capability (`FR-NET-05` MSE/PE encryption) is missing in `librqbit 9.1.0`, and two **Should** items (`FR-FILE-03` granular priorities, `FR-IPF` hot-reload) have documented spec-compliant fallbacks. Per the §5.6 decision rule (< 3 major gaps), Bark Torrent **proceeds with `librqbit 9.1.0`** behind the `Engine` trait.
