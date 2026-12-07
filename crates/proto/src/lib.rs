//! Shared wire protocol and serialization types for Bark Torrent.
//!
//! `bark-proto` is the single source of truth for IPC (JSON-RPC 2.0) and REST API
//! data structures shared across `bark-daemon`, `bark-webui`, and `bark-cli`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Current local IPC protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Minimum supported local IPC protocol version.
pub const MIN_PROTOCOL_VERSION: u32 = 1;

/// Maximum JSON-RPC message size in bytes (16 MiB).
pub const MAX_IPC_MESSAGE_BYTES: usize = 16 * 1024 * 1024;

/// Short, stable numeric identifier for a torrent within a session.
pub type TorrentId = u32;

/// Stable machine-readable error codes returned across IPC, REST, and CLI JSON output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ErrorCode {
    /// No torrent with the requested ID or info hash.
    NotFound,
    /// Invalid user argument, unparsable rate, or malformed path.
    InvalidInput,
    /// Malformed bencode, bad magnet URI, or oversized torrent metadata.
    InvalidTorrent,
    /// Torrent already exists in the session.
    Duplicate,
    /// Filesystem I/O error.
    Io,
    /// Insufficient disk space.
    DiskFull,
    /// Path not writable or outside `allowed_roots`.
    PermissionDenied,
    /// Network, tracker, or URL fetch failure.
    Network,
    /// Feature is not supported by the active torrent engine.
    Unsupported,
    /// Operation is invalid in the current torrent state.
    Conflict,
    /// Client could not reach or start the daemon.
    DaemonUnavailable,
    /// Client and daemon protocol versions are incompatible.
    ProtocolMismatch,
    /// Web UI or REST API authentication failure.
    Unauthorized,
    /// Unexpected internal error.
    Internal,
}

impl ErrorCode {
    /// Returns the canonical kebab-case string for this error code.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not-found",
            Self::InvalidInput => "invalid-input",
            Self::InvalidTorrent => "invalid-torrent",
            Self::Duplicate => "duplicate",
            Self::Io => "io",
            Self::DiskFull => "disk-full",
            Self::PermissionDenied => "permission-denied",
            Self::Network => "network",
            Self::Unsupported => "unsupported",
            Self::Conflict => "conflict",
            Self::DaemonUnavailable => "daemon-unavailable",
            Self::ProtocolMismatch => "protocol-mismatch",
            Self::Unauthorized => "unauthorized",
            Self::Internal => "internal",
        }
    }

    /// Maps an error code to the CLI exit code defined in spec §12.5.
    #[must_use]
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::NotFound => 3,
            Self::InvalidInput | Self::InvalidTorrent => 4,
            Self::DaemonUnavailable | Self::ProtocolMismatch => 5,
            Self::Io | Self::DiskFull | Self::PermissionDenied => 6,
            Self::Network => 7,
            Self::Duplicate => 8,
            Self::Unsupported => 9,
            Self::Conflict | Self::Unauthorized | Self::Internal => 1,
        }
    }
}

/// Structured error payload used in CLI `--json` and REST responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorPayload {
    /// Machine-readable error code.
    pub code: ErrorCode,
    /// Human-readable error message.
    pub message: String,
    /// Optional remediation hint for the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// Lifecycle state of a torrent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TorrentState {
    /// Fetching torrent metadata from peers or DHT.
    FetchingMetadata,
    /// Waiting in the queue for an active slot.
    Queued,
    /// Verifying piece hashes on disk.
    Checking,
    /// Actively downloading pieces.
    Downloading,
    /// Completed and seeding to peers.
    Seeding,
    /// Paused by the user or schedule.
    Paused,
    /// Stopped after reaching a seeding goal.
    Completed,
    /// Moving storage data to a new location.
    Moving,
    /// Stopped due to an error.
    Error,
}

impl TorrentState {
    /// Returns the accessibility symbol for this state (NFR-22).
    #[must_use]
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::FetchingMetadata => "?",
            Self::Queued => "…",
            Self::Checking => "⟳",
            Self::Downloading => "↓",
            Self::Seeding => "↑",
            Self::Paused => "‖",
            Self::Completed => "✔",
            Self::Moving => "⇄",
            Self::Error => "✖",
        }
    }

    /// Returns the canonical lowercase label for this state.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FetchingMetadata => "fetching-metadata",
            Self::Queued => "queued",
            Self::Checking => "checking",
            Self::Downloading => "downloading",
            Self::Seeding => "seeding",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Moving => "moving",
            Self::Error => "error",
        }
    }
}

/// File download priority level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilePriority {
    /// File is deselected and skipped.
    Skip,
    /// Lower priority than normal.
    Low,
    /// Default priority.
    Normal,
    /// Higher priority than normal.
    High,
}

/// Capabilities reported by the daemon's active torrent engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EngineCapabilities {
    /// Whether Protocol Encryption (MSE/PE) is supported.
    pub mse_encryption: bool,
    /// Whether uTP (BEP 29) transport is supported.
    pub utp: bool,
    /// Whether Peer Exchange (BEP 11) is supported.
    pub pex: bool,
    /// Whether Local Service Discovery (BEP 14) is supported.
    pub lsd: bool,
    /// Whether SOCKS5/HTTP proxy for peers is supported.
    pub proxy_peers: bool,
    /// Whether binding to a specific network interface is supported.
    pub interface_bind: bool,
    /// Whether pre-connection IP filtering is supported.
    pub ip_filter: bool,
    /// Whether BitTorrent v2 / hybrid torrents are supported.
    pub bittorrent_v2: bool,
    /// Whether per-torrent runtime rate limits are supported.
    pub per_torrent_limits: bool,
}

/// Version and build metadata returned by `bark --version --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionOutput {
    /// Always `true` for successful JSON responses.
    pub ok: bool,
    /// Binary / package name.
    pub name: String,
    /// Semantic version string.
    pub version: String,
    /// Active engine identifier.
    pub engine: String,
    /// Enabled Cargo feature flags.
    pub features: Vec<String>,
}

/// JSON-RPC 2.0 `hello` handshake parameters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloParams {
    /// Client identifier (for example `bark-cli`).
    pub client: String,
    /// Client semantic version.
    pub version: String,
    /// Requested IPC protocol version.
    pub protocol: u32,
}

/// JSON-RPC 2.0 `hello` handshake response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloResult {
    /// Daemon semantic version.
    pub daemon_version: String,
    /// Active IPC protocol version.
    pub protocol: u32,
    /// Minimum supported IPC protocol version.
    pub min_protocol: u32,
    /// Active engine capabilities.
    pub capabilities: EngineCapabilities,
}

/// Rate limits in bytes per second (`0` or `None` means unlimited).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RateLimits {
    /// Download limit in bytes/sec (`None` = unlimited).
    pub download_bps: Option<u64>,
    /// Upload limit in bytes/sec (`None` = unlimited).
    pub upload_bps: Option<u64>,
}

/// Source used to add a torrent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum TorrentSourceDto {
    /// Magnet URI.
    Magnet(String),
    /// Path to a local `.torrent` file on disk.
    File(PathBuf),
    /// Base64-encoded `.torrent` file bytes.
    BytesBase64(String),
    /// HTTP(S) URL pointing to a `.torrent` file.
    Url(String),
}

/// Options supplied when adding a torrent.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AddOptionsDto {
    /// Destination directory override.
    pub save_path: Option<PathBuf>,
    /// Add in paused state.
    pub paused: bool,
    /// Explicit zero-based file indices to download.
    pub selected_files: Option<Vec<usize>>,
    /// Enable sequential piece downloading.
    pub sequential: bool,
    /// Labels to attach to the torrent.
    pub labels: Vec<String>,
    /// Optional category name.
    pub category: Option<String>,
    /// Per-torrent rate limits.
    pub limits: Option<RateLimits>,
    /// Skip initial piece hash check when possible.
    pub skip_check: bool,
    /// Fail instead of returning `duplicate: true` if already present.
    pub fail_on_duplicate: bool,
}

/// Parameters for `torrent.add`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TorrentAddParams {
    /// Torrent source.
    pub source: TorrentSourceDto,
    /// Add options.
    #[serde(default)]
    pub options: AddOptionsDto,
}

/// Result of adding a torrent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddOutcome {
    /// Assigned or existing torrent ID.
    pub id: TorrentId,
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Display name of the torrent.
    pub name: String,
    /// Whether the torrent already existed in the session.
    pub duplicate: bool,
}

/// Selector targeting one or more torrents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
pub enum SelectorDto {
    /// Single numeric torrent ID.
    One(TorrentId),
    /// Explicit list of torrent IDs.
    Many(Vec<TorrentId>),
    /// Info hash prefix (at least 6 hex characters).
    HashPrefix(String),
    /// Every torrent in the session.
    All,
    /// Torrents matching a query filter.
    Filter(ListQuery),
}

/// Sortable fields for listing torrents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortField {
    /// Numeric torrent ID.
    #[default]
    Id,
    /// Display name.
    Name,
    /// Lifecycle state.
    State,
    /// Completion progress.
    Progress,
    /// Total size in bytes.
    Size,
    /// Current download rate.
    DownRate,
    /// Current upload rate.
    UpRate,
    /// Share ratio.
    Ratio,
    /// Added timestamp.
    AddedAt,
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortDir {
    /// Ascending order.
    #[default]
    Asc,
    /// Descending order.
    Desc,
}

/// Query parameters for `torrent.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListQuery {
    /// Optional lifecycle state filter.
    pub state: Option<TorrentState>,
    /// Optional label filter.
    pub label: Option<String>,
    /// Optional substring filter on torrent name (case-insensitive).
    pub filter: Option<String>,
    /// Sort field.
    #[serde(default)]
    pub sort: SortField,
    /// Sort direction.
    #[serde(default)]
    pub sort_dir: SortDir,
}

/// Summary representation of a torrent in lists and `bark list --json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TorrentSummary {
    /// Numeric torrent ID.
    pub id: TorrentId,
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Display name.
    pub name: String,
    /// Current lifecycle state.
    pub state: TorrentState,
    /// Completion progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Selected total size in bytes.
    pub size: u64,
    /// Downloaded bytes.
    pub downloaded: u64,
    /// Uploaded bytes.
    pub uploaded: u64,
    /// Download rate in bytes/sec.
    pub down_rate: u64,
    /// Upload rate in bytes/sec.
    pub up_rate: u64,
    /// Estimated time remaining in seconds.
    pub eta: Option<u64>,
    /// Share ratio (`uploaded / downloaded`).
    pub ratio: f32,
    /// Connected peer count.
    pub peers: u32,
    /// Connected seed count.
    pub seeds: u32,
    /// Attached labels.
    pub labels: Vec<String>,
    /// Optional category.
    pub category: Option<String>,
    /// Queue position (1-based).
    pub queue_pos: u32,
    /// Added timestamp (RFC 3339).
    pub added_at: String,
    /// Completion timestamp (RFC 3339), if completed.
    pub completed_at: Option<String>,
    /// Error message when `state == Error`.
    pub error: Option<String>,
}

/// File entry inside a torrent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileEntry {
    /// Zero-based file index.
    pub index: usize,
    /// Sanitized path relative to the torrent save directory.
    pub path: String,
    /// File length in bytes.
    pub size: u64,
    /// File progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// File priority.
    pub priority: FilePriority,
}

/// Connected peer details.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeerInfo {
    /// Peer socket address.
    pub addr: String,
    /// Decoded client name, if known.
    pub client: Option<String>,
    /// Active peer flags (`enc`, `utp`, `incoming`, `seed`).
    pub flags: Vec<String>,
    /// Peer progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Download rate from this peer in bytes/sec.
    pub down_rate: u64,
    /// Upload rate to this peer in bytes/sec.
    pub up_rate: u64,
    /// Discovery source (`tracker`, `dht`, `pex`, `lsd`, `incoming`).
    pub source: String,
}

/// Tracker entry details.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerInfo {
    /// Tracker announce URL.
    pub url: String,
    /// Tracker tier index.
    pub tier: u32,
    /// Current tracker status (`working`, `updating`, `error`, `disabled`).
    pub status: String,
    /// Reported seeder count.
    pub seeders: Option<u32>,
    /// Reported leecher count.
    pub leechers: Option<u32>,
    /// Last announce timestamp (RFC 3339).
    pub last_announce: Option<String>,
    /// Next announce timestamp (RFC 3339).
    pub next_announce: Option<String>,
    /// Last status or error message.
    pub message: Option<String>,
}

/// Detailed torrent inspection payload (`bark info`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TorrentDetails {
    /// Numeric torrent ID.
    pub id: TorrentId,
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Display name.
    pub name: String,
    /// Current lifecycle state.
    pub state: TorrentState,
    /// Completion progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Selected total size in bytes.
    pub size: u64,
    /// Downloaded bytes.
    pub downloaded: u64,
    /// Uploaded bytes.
    pub uploaded: u64,
    /// Download rate in bytes/sec.
    pub down_rate: u64,
    /// Upload rate in bytes/sec.
    pub up_rate: u64,
    /// Estimated time remaining in seconds.
    pub eta: Option<u64>,
    /// Share ratio (`uploaded / downloaded`).
    pub ratio: f32,
    /// Connected peer count.
    pub peer_count: u32,
    /// Connected seed count.
    pub seeds: u32,
    /// Attached labels.
    pub labels: Vec<String>,
    /// Optional category.
    pub category: Option<String>,
    /// Queue position (1-based).
    pub queue_pos: u32,
    /// Added timestamp (RFC 3339).
    pub added_at: String,
    /// Completion timestamp (RFC 3339), if completed.
    pub completed_at: Option<String>,
    /// Error message when `state == Error`.
    pub error: Option<String>,
    /// Save path on disk.
    pub save_path: PathBuf,
    /// Piece length in bytes.
    pub piece_size: u64,
    /// Total piece count.
    pub pieces: u32,
    /// Whether BEP 27 private flag is set.
    pub private: bool,
    /// Reconstructed magnet URI.
    pub magnet: String,
    /// Optional torrent comment.
    pub comment: Option<String>,
    /// Optional creator string.
    pub created_by: Option<String>,
    /// Files inside the torrent.
    pub files: Vec<FileEntry>,
    /// Connected peers.
    pub peers: Vec<PeerInfo>,
    /// Configured trackers.
    pub trackers: Vec<TrackerInfo>,
}

/// Session-wide statistics (`bark stats`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SessionStats {
    /// Total download speed in bytes/sec.
    pub down_rate: u64,
    /// Total upload speed in bytes/sec.
    pub up_rate: u64,
    /// Active (non-paused, non-queued) torrent count.
    pub active: u32,
    /// Downloading torrent count.
    pub downloading: u32,
    /// Seeding torrent count.
    pub seeding: u32,
    /// Paused torrent count.
    pub paused: u32,
    /// Queued torrent count.
    pub queued: u32,
    /// Connected peer total.
    pub peers: u32,
    /// Known DHT node count.
    pub dht_nodes: u32,
    /// Available disk space in the default download directory.
    pub free_disk: u64,
    /// Whether alt speed mode is enabled.
    pub alt_speed: bool,
    /// Active schedule mode (`normal`, `alt`, `off`, or `manual`).
    pub schedule_mode: String,
    /// Daemon uptime in seconds.
    pub uptime: u64,
}

/// Change to apply to a single file in a torrent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileChange {
    /// Zero-based file index.
    pub index: usize,
    /// New file priority.
    pub priority: FilePriority,
}

/// Queue movement direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum QueueMove {
    /// Move one slot earlier.
    Up,
    /// Move one slot later.
    Down,
    /// Move to the front of the queue.
    Top,
    /// Move to the end of the queue.
    Bottom,
}

/// Partial update to torrent options.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct TorrentOptionsPatch {
    /// Optional display name override.
    pub name: Option<String>,
    /// Toggle sequential piece downloading.
    pub sequential: Option<bool>,
    /// Per-torrent rate limits.
    pub limits: Option<RateLimits>,
    /// Per-torrent ratio seeding goal.
    pub ratio_goal: Option<f64>,
    /// Per-torrent seeding duration goal in seconds.
    pub seed_time_goal_secs: Option<u64>,
    /// Labels to add.
    #[serde(default)]
    pub add_labels: Vec<String>,
    /// Labels to remove.
    #[serde(default)]
    pub remove_labels: Vec<String>,
}

/// Per-torrent failure in a bulk action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkFailure {
    /// Torrent ID that failed.
    pub id: TorrentId,
    /// Error code.
    pub code: ErrorCode,
    /// Error message.
    pub message: String,
}

/// Result of a bulk action (`pause`, `resume`, `remove`, `recheck`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BulkActionResult {
    /// True if all targeted torrents succeeded.
    pub ok: bool,
    /// IDs that succeeded.
    pub succeeded: Vec<TorrentId>,
    /// Failures encountered for individual IDs.
    pub failed: Vec<BulkFailure>,
}

/// Daemon status returned by `daemon.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonStatus {
    /// Daemon version.
    pub version: String,
    /// Process ID.
    pub pid: u32,
    /// Uptime in seconds.
    pub uptime_secs: u64,
    /// IPC socket or named pipe path.
    pub socket_path: PathBuf,
    /// Data directory path.
    pub data_dir: PathBuf,
    /// Download directory path.
    pub download_dir: PathBuf,
    /// Managed torrent count.
    pub torrent_count: usize,
    /// Listening BitTorrent port, if bound.
    pub listen_port: Option<u16>,
    /// Active Web UI URL, if enabled.
    pub webui_url: Option<String>,
    /// Active engine capabilities.
    pub capabilities: EngineCapabilities,
}

/// Batched progress update for a single torrent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProgressDelta {
    /// Torrent ID.
    pub id: TorrentId,
    /// Updated completion progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Updated download rate in bytes/sec.
    pub down_rate: u64,
    /// Updated upload rate in bytes/sec.
    pub up_rate: u64,
    /// Updated ETA in seconds.
    pub eta_secs: Option<u64>,
    /// Connected peer count.
    pub peers: u16,
    /// Connected seed count.
    pub seeds: u16,
    /// Updated share ratio.
    pub ratio: f32,
}

/// Severity level for status notices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoticeLevel {
    /// Informational notice.
    Info,
    /// Success notice.
    Success,
    /// Warning notice.
    Warning,
    /// Error notice.
    Error,
}

/// Full state snapshot sent upon event subscription or after lag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSnapshot {
    /// Monotonic event sequence number.
    pub seq: u64,
    /// All torrents currently in the session.
    pub torrents: Vec<TorrentSummary>,
    /// Current session-wide statistics.
    pub stats: SessionStats,
    /// Monotonic config version counter.
    pub config_version: u64,
}

/// Real-time event emitted by the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "kebab-case")]
pub enum Event {
    /// Initial or resynchronized full snapshot.
    Snapshot(SessionSnapshot),
    /// A new torrent was added.
    TorrentAdded(TorrentSummary),
    /// A torrent was removed.
    TorrentRemoved {
        /// Removed torrent ID.
        id: TorrentId,
    },
    /// A torrent changed lifecycle state.
    TorrentStateChanged {
        /// Torrent ID.
        id: TorrentId,
        /// Previous state.
        old: TorrentState,
        /// Next state.
        new: TorrentState,
    },
    /// Batched progress deltas for active torrents.
    TorrentProgress(Vec<ProgressDelta>),
    /// Magnet metadata resolved.
    TorrentMetadataReady {
        /// Torrent ID.
        id: TorrentId,
        /// Resolved name.
        name: String,
        /// Total size in bytes.
        size: u64,
        /// File count.
        files: u32,
    },
    /// Torrent finished downloading.
    TorrentCompleted {
        /// Torrent ID.
        id: TorrentId,
    },
    /// Torrent entered an error state.
    TorrentError {
        /// Torrent ID.
        id: TorrentId,
        /// Error classification.
        kind: ErrorCode,
        /// Error description.
        message: String,
    },
    /// Periodic session stats update.
    SessionStats(SessionStats),
    /// Global rate limits changed.
    LimitsChanged(RateLimits),
    /// Alt-speed toggle changed.
    AltSpeedChanged(bool),
    /// Status notice for interactive clients.
    Notice {
        /// Severity level.
        level: NoticeLevel,
        /// Notice text.
        message: String,
    },
    /// Daemon is shutting down cleanly.
    DaemonShuttingDown,
}

/// JSON-RPC 2.0 request envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcRequest {
    /// Protocol marker (`"2.0"`).
    pub jsonrpc: String,
    /// Request correlation ID (`None` for notifications).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<serde_json::Value>,
    /// Method name.
    pub method: String,
    /// Method parameters.
    #[serde(default)]
    pub params: serde_json::Value,
}

/// JSON-RPC 2.0 error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcError {
    /// Numeric JSON-RPC error code.
    pub code: i64,
    /// Error message.
    pub message: String,
    /// Structured Bark error payload.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<ErrorPayload>,
}

/// JSON-RPC 2.0 response envelope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcResponse {
    /// Protocol marker (`"2.0"`).
    pub jsonrpc: String,
    /// Correlation ID matching the request.
    pub id: serde_json::Value,
    /// Successful result value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
    /// Error object when the call failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

/// JSON-RPC 2.0 notification envelope (used for `event` streams).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JsonRpcNotification {
    /// Protocol marker (`"2.0"`).
    pub jsonrpc: String,
    /// Notification method (for example `"event"`).
    pub method: String,
    /// Notification parameters.
    pub params: serde_json::Value,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_code_serializes_as_kebab_case() {
        let encoded = serde_json::to_string(&ErrorCode::InvalidTorrent).unwrap();
        assert_eq!(encoded, "\"invalid-torrent\"");

        let decoded: ErrorCode = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, ErrorCode::InvalidTorrent);
        assert_eq!(decoded.exit_code(), 4);
    }

    #[test]
    fn torrent_state_round_trip() {
        let state = TorrentState::FetchingMetadata;
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(json, "\"fetching-metadata\"");
        let parsed: TorrentState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, state);
    }

    #[test]
    fn json_rpc_request_round_trip() {
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_owned(),
            id: Some(serde_json::json!(1)),
            method: "hello".to_owned(),
            params: serde_json::to_value(HelloParams {
                client: "bark-cli".to_owned(),
                version: "0.1.0".to_owned(),
                protocol: PROTOCOL_VERSION,
            })
            .unwrap(),
        };
        let encoded = serde_json::to_string(&req).unwrap();
        let decoded: JsonRpcRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, req);
    }
}
