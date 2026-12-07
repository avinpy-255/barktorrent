//! Core domain types, engine abstraction trait, and event types (`§6`–`§7`).

use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use url::Url;

use crate::CoreError;

/// Short, stable numeric torrent identifier exposed to users.
pub type TorrentId = u32;

/// Opaque identifier used by an [`Engine`] backend to address a managed torrent.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EngineTorrentId(pub String);

/// Lifecycle state of a torrent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorrentState {
    /// Fetching metadata from peers or DHT.
    FetchingMetadata,
    /// Waiting for an active queue slot.
    Queued,
    /// Checking existing pieces on disk.
    Checking,
    /// Actively downloading.
    Downloading,
    /// Completed and seeding.
    Seeding,
    /// Paused.
    Paused,
    /// Completed and stopped after reaching a seeding goal.
    Completed,
    /// Moving storage data to a new location.
    Moving,
    /// Stopped due to an error.
    Error,
}

/// Machine-readable error category for `CoreError` and events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorCode {
    /// No torrent matched the supplied identifier or info hash.
    NotFound,
    /// Invalid user argument, rate expression, or path.
    InvalidInput,
    /// Malformed `.torrent` file, bad magnet URI, or oversized metadata.
    InvalidTorrent,
    /// Torrent already exists in the session.
    Duplicate,
    /// Filesystem I/O failure.
    Io,
    /// Destination volume ran out of free space.
    DiskFull,
    /// Path is not writable or outside `allowed_roots`.
    PermissionDenied,
    /// Network, tracker, or remote URL failure.
    Network,
    /// Operation unsupported by the underlying torrent engine.
    Unsupported,
    /// Operation invalid for the torrent's current state.
    Conflict,
    /// Daemon could not be reached or auto-started.
    DaemonUnavailable,
    /// Client and daemon IPC protocol versions do not match.
    ProtocolMismatch,
    /// Authentication failure for Web UI or REST API.
    Unauthorized,
    /// Unexpected internal error.
    Internal,
}

/// Input source for adding a torrent.
#[derive(Debug, Clone)]
pub enum TorrentSource {
    /// Magnet URI (`magnet:?...`).
    Magnet(String),
    /// Path to a local `.torrent` file.
    File(PathBuf),
    /// Raw `.torrent` file bytes.
    Bytes(Vec<u8>),
    /// HTTP(S) URL pointing to a `.torrent` file.
    Url(Url),
}

/// Rate limits in bytes per second (`None` = unlimited).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RateLimits {
    /// Download rate limit in bytes/sec.
    pub download_bps: Option<u64>,
    /// Upload rate limit in bytes/sec.
    pub upload_bps: Option<u64>,
}

/// Scope for [`Engine::set_limits`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LimitScope {
    /// Global session limits.
    Global,
    /// Per-torrent limits.
    Torrent(EngineTorrentId),
}

/// File download priority.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilePriority {
    /// File is skipped.
    Skip,
    /// Low priority.
    Low,
    /// Normal priority.
    Normal,
    /// High priority.
    High,
}

/// Options provided when adding a torrent.
#[derive(Debug, Clone, Default)]
pub struct AddOptions {
    /// Destination save path override.
    pub save_path: Option<PathBuf>,
    /// Start paused.
    pub paused: bool,
    /// Explicit file indices to select.
    pub selected_files: Option<Vec<usize>>,
    /// Sequential piece order.
    pub sequential: bool,
    /// Labels to attach.
    pub labels: Vec<String>,
    /// Optional category name.
    pub category: Option<String>,
    /// Per-torrent rate limits.
    pub limits: Option<RateLimits>,
    /// Skip hash check if possible.
    pub skip_check: bool,
    /// Return `CoreError::Duplicate` if already present.
    pub fail_on_duplicate: bool,
    /// Intake source tag for persistence (`magnet`, `file`, `url`, `rss`, `watch`).
    pub source_tag: Option<String>,
}

/// Outcome of adding a torrent to the session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddOutcome {
    /// Assigned or existing torrent ID.
    pub id: TorrentId,
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Display name.
    pub name: String,
    /// True when the torrent already existed in the session.
    pub duplicate: bool,
}

/// Sortable torrent fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortField {
    /// Numeric torrent ID.
    #[default]
    Id,
    /// Display name.
    Name,
    /// Lifecycle state.
    State,
    /// Progress.
    Progress,
    /// Total size.
    Size,
    /// Download rate.
    DownRate,
    /// Upload rate.
    UpRate,
    /// Share ratio.
    Ratio,
    /// Added timestamp.
    AddedAt,
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortDir {
    /// Ascending.
    #[default]
    Asc,
    /// Descending.
    Desc,
}

/// Filter and sort options for listing torrents.
#[derive(Debug, Clone, Default)]
pub struct ListQuery {
    /// Optional state filter.
    pub state: Option<TorrentState>,
    /// Optional label filter.
    pub label: Option<String>,
    /// Optional case-insensitive name substring filter.
    pub filter: Option<String>,
    /// Sort field.
    pub sort: SortField,
    /// Sort direction.
    pub sort_dir: SortDir,
}

/// Selector matching one or more torrents.
#[derive(Debug, Clone)]
pub enum Selector {
    /// Single numeric ID.
    One(TorrentId),
    /// Multiple numeric IDs.
    Many(Vec<TorrentId>),
    /// Info hash prefix (at least 6 hex chars).
    HashPrefix(String),
    /// All torrents.
    All,
    /// Torrents matching a query.
    Filter(ListQuery),
}

/// File entry inside a torrent.
#[derive(Debug, Clone, PartialEq)]
pub struct FileEntry {
    /// Zero-based file index.
    pub index: usize,
    /// Relative sanitized path.
    pub path: String,
    /// File length in bytes.
    pub size: u64,
    /// Completion progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// File priority.
    pub priority: FilePriority,
}

/// File selection/priority change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Zero-based file index.
    pub index: usize,
    /// Target priority.
    pub priority: FilePriority,
}

/// Connected peer information.
#[derive(Debug, Clone, PartialEq)]
pub struct PeerInfo {
    /// Socket address.
    pub addr: String,
    /// Peer client name, if known.
    pub client: Option<String>,
    /// Active flags (`enc`, `utp`, `incoming`, `seed`).
    pub flags: Vec<String>,
    /// Peer progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Download rate in bytes/sec.
    pub down_rate: u64,
    /// Upload rate in bytes/sec.
    pub up_rate: u64,
    /// Discovery source (`tracker`, `dht`, `pex`, `lsd`, `incoming`).
    pub source: String,
}

/// Tracker status information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackerInfo {
    /// Tracker announce URL.
    pub url: String,
    /// Tier index.
    pub tier: u32,
    /// Status string.
    pub status: String,
    /// Seeders reported by tracker.
    pub seeders: Option<u32>,
    /// Leechers reported by tracker.
    pub leechers: Option<u32>,
    /// Last announce timestamp (RFC 3339).
    pub last_announce: Option<String>,
    /// Next announce timestamp (RFC 3339).
    pub next_announce: Option<String>,
    /// Last status/error message.
    pub message: Option<String>,
}

/// Summary view of a torrent.
#[derive(Debug, Clone, PartialEq)]
pub struct TorrentSummary {
    /// Numeric torrent ID.
    pub id: TorrentId,
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Display name.
    pub name: String,
    /// Current state.
    pub state: TorrentState,
    /// Completion progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Total selected size in bytes.
    pub size: u64,
    /// Downloaded bytes.
    pub downloaded: u64,
    /// Uploaded bytes.
    pub uploaded: u64,
    /// Download rate in bytes/sec.
    pub down_rate: u64,
    /// Upload rate in bytes/sec.
    pub up_rate: u64,
    /// Estimated seconds remaining.
    pub eta_secs: Option<u64>,
    /// Share ratio.
    pub ratio: f32,
    /// Connected peers.
    pub peers: u32,
    /// Connected seeds.
    pub seeds: u32,
    /// Labels.
    pub labels: Vec<String>,
    /// Optional category.
    pub category: Option<String>,
    /// 1-based queue position.
    pub queue_pos: u32,
    /// Added timestamp (Unix seconds).
    pub added_at: i64,
    /// Completed timestamp (Unix seconds).
    pub completed_at: Option<i64>,
    /// Error message when `state == Error`.
    pub error: Option<String>,
}

/// Detailed view of a torrent.
#[derive(Debug, Clone, PartialEq)]
pub struct TorrentDetails {
    /// Summary fields.
    pub summary: TorrentSummary,
    /// Save path on disk.
    pub save_path: PathBuf,
    /// Piece length in bytes.
    pub piece_size: u64,
    /// Total piece count.
    pub piece_count: u32,
    /// Whether BEP 27 private flag is set.
    pub private: bool,
    /// Reconstructed magnet URI.
    pub magnet: String,
    /// Optional comment.
    pub comment: Option<String>,
    /// Optional creator string.
    pub created_by: Option<String>,
    /// Files in the torrent.
    pub files: Vec<FileEntry>,
    /// Connected peers.
    pub peers: Vec<PeerInfo>,
    /// Configured trackers.
    pub trackers: Vec<TrackerInfo>,
}

/// Session-wide statistics.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SessionStats {
    /// Aggregate download rate in bytes/sec.
    pub down_rate: u64,
    /// Aggregate upload rate in bytes/sec.
    pub up_rate: u64,
    /// Active torrent count.
    pub active: u32,
    /// Downloading torrent count.
    pub downloading: u32,
    /// Seeding torrent count.
    pub seeding: u32,
    /// Paused torrent count.
    pub paused: u32,
    /// Queued torrent count.
    pub queued: u32,
    /// Total connected peers.
    pub peers: u32,
    /// Known DHT nodes.
    pub dht_nodes: u32,
    /// Free disk bytes on the default download directory.
    pub free_disk: u64,
    /// Whether alt-speed mode is active.
    pub alt_speed_on: bool,
    /// Active schedule mode (`manual`, `normal`, `alt`, `off`).
    pub schedule_mode: String,
    /// Daemon uptime in seconds.
    pub uptime: u64,
}

/// Queue movement command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueMove {
    /// Move one slot earlier.
    Up,
    /// Move one slot later.
    Down,
    /// Move to front.
    Top,
    /// Move to end.
    Bottom,
}

/// Partial update for torrent metadata/options.
#[derive(Debug, Clone, Default)]
pub struct TorrentOptionsPatch {
    /// Optional display name override.
    pub name: Option<String>,
    /// Toggle sequential piece downloading.
    pub sequential: Option<bool>,
    /// Per-torrent rate limits.
    pub limits: Option<RateLimits>,
    /// Per-torrent ratio goal.
    pub ratio_goal: Option<f64>,
    /// Per-torrent seed time goal in seconds.
    pub seed_time_goal_secs: Option<u64>,
    /// Labels to add.
    pub add_labels: Vec<String>,
    /// Labels to remove.
    pub remove_labels: Vec<String>,
}

/// Tracker list modification.
#[derive(Debug, Clone)]
pub enum TrackerEdit {
    /// Add tracker URLs.
    Add(Vec<String>),
    /// Remove tracker URLs.
    Remove(Vec<String>),
    /// Replace full tracker list.
    Replace(Vec<String>),
}

/// Capabilities reported by the active [`Engine`] implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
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
    /// Whether runtime per-torrent rate limits are supported.
    pub per_torrent_limits: bool,
}

/// Engine-reported live statistics and metadata for one torrent.
#[derive(Debug, Clone)]
pub struct EngineTorrentSnapshot {
    /// Engine handle ID.
    pub engine_id: EngineTorrentId,
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Name from metadata or magnet.
    pub name: String,
    /// Engine-level state.
    pub state: TorrentState,
    /// Completion progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Selected bytes total.
    pub total_bytes: u64,
    /// Downloaded bytes.
    pub downloaded_bytes: u64,
    /// Uploaded bytes.
    pub uploaded_bytes: u64,
    /// Download rate in bytes/sec.
    pub down_rate: u64,
    /// Upload rate in bytes/sec.
    pub up_rate: u64,
    /// ETA in seconds.
    pub eta_secs: Option<u64>,
    /// Connected peer count.
    pub peers: u32,
    /// Connected seed count.
    pub seeds: u32,
    /// Piece size in bytes.
    pub piece_size: u64,
    /// Total pieces.
    pub piece_count: u32,
    /// Private flag.
    pub private: bool,
    /// Save path on disk.
    pub save_path: PathBuf,
    /// Comment from metadata.
    pub comment: Option<String>,
    /// Creator from metadata.
    pub created_by: Option<String>,
    /// Files list.
    pub files: Vec<FileEntry>,
    /// Error message when `state == Error`.
    pub error: Option<String>,
    /// Error classification when `state == Error`.
    pub error_code: Option<ErrorCode>,
}

/// Request passed to [`Engine::add`].
#[derive(Debug, Clone)]
pub struct EngineAddRequest {
    /// Input torrent source.
    pub source: TorrentSource,
    /// Destination save directory.
    pub save_path: PathBuf,
    /// Add in paused state.
    pub paused: bool,
    /// Explicit zero-based file indices to download.
    pub selected_files: Option<Vec<usize>>,
    /// Per-torrent rate limits.
    pub limits: RateLimits,
    /// Skip hash check when possible.
    pub skip_check: bool,
}

/// Outcome returned by [`Engine::add`].
#[derive(Debug, Clone)]
pub struct EngineAddResult {
    /// Engine handle ID.
    pub engine_id: EngineTorrentId,
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Torrent name.
    pub name: String,
    /// Save path used.
    pub save_path: PathBuf,
    /// Whether the engine already held this torrent.
    pub duplicate: bool,
}

/// Notice severity level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeLevel {
    /// Informational.
    Info,
    /// Success.
    Success,
    /// Warning.
    Warning,
    /// Error.
    Error,
}

/// Batched progress delta for one torrent.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressDelta {
    /// Torrent ID.
    pub id: TorrentId,
    /// Completion progress (`0.0`..=`1.0`).
    pub progress: f32,
    /// Download rate in bytes/sec.
    pub down_rate: u64,
    /// Upload rate in bytes/sec.
    pub up_rate: u64,
    /// ETA in seconds.
    pub eta_secs: Option<u64>,
    /// Connected peers.
    pub peers: u16,
    /// Connected seeds.
    pub seeds: u16,
    /// Share ratio.
    pub ratio: f32,
}

/// Snapshot of the full session state.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionSnapshot {
    /// Monotonic event sequence number.
    pub seq: u64,
    /// All torrents in the session.
    pub torrents: Vec<TorrentSummary>,
    /// Session-wide stats.
    pub stats: SessionStats,
    /// Config version counter.
    pub config_version: u64,
}

/// Event emitted by the session actor.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Full snapshot.
    Snapshot(SessionSnapshot),
    /// Torrent added.
    TorrentAdded(TorrentSummary),
    /// Torrent removed.
    TorrentRemoved {
        /// Torrent ID.
        id: TorrentId,
    },
    /// Torrent changed state.
    TorrentStateChanged {
        /// Torrent ID.
        id: TorrentId,
        /// Old state.
        old: TorrentState,
        /// New state.
        new: TorrentState,
    },
    /// Batched progress deltas.
    TorrentProgress(Vec<ProgressDelta>),
    /// Magnet metadata resolved.
    TorrentMetadataReady {
        /// Torrent ID.
        id: TorrentId,
        /// Name.
        name: String,
        /// Total bytes.
        size: u64,
        /// File count.
        files: u32,
    },
    /// Torrent completed.
    TorrentCompleted {
        /// Torrent ID.
        id: TorrentId,
    },
    /// Torrent entered error state.
    TorrentError {
        /// Torrent ID.
        id: TorrentId,
        /// Error code.
        kind: ErrorCode,
        /// Error message.
        message: String,
    },
    /// Periodic session stats.
    SessionStats(SessionStats),
    /// Global limits updated.
    LimitsChanged(RateLimits),
    /// Alt-speed mode changed.
    AltSpeedChanged(bool),
    /// Interactive status notice.
    Notice {
        /// Severity.
        level: NoticeLevel,
        /// Message.
        message: String,
    },
    /// Daemon shutting down.
    DaemonShuttingDown,
}

/// Wrapper attaching a monotonic sequence number to a broadcast [`Event`].
#[derive(Debug, Clone)]
pub struct SequencedEvent {
    /// Monotonic sequence number.
    pub seq: u64,
    /// Event payload.
    pub event: Event,
}

/// Async stream reader abstraction used for streaming torrent files (`§6.1`).
pub trait StreamReader: tokio::io::AsyncRead + tokio::io::AsyncSeek + Send + Unpin {}
impl<T: tokio::io::AsyncRead + tokio::io::AsyncSeek + Send + Unpin> StreamReader for T {}

/// Abstraction over the underlying BitTorrent protocol engine (`§6.1`).
///
/// The primary implementation wraps `librqbit`; unit tests use `FakeEngine`.
#[async_trait]
pub trait Engine: Send + Sync + 'static {
    /// Returns the human-readable name of this engine backend.
    fn name(&self) -> &'static str;

    /// Reports which optional protocol features are supported by this backend.
    fn capabilities(&self) -> EngineCapabilities;

    /// Returns the active listening port if bound.
    fn listen_port(&self) -> Option<u16>;

    /// Lists all torrents currently managed inside the engine (used for startup reconciliation).
    async fn list_torrents(&self) -> Vec<EngineTorrentSnapshot>;

    /// Adds a torrent from magnet, file, bytes, or URL.
    async fn add(&self, req: EngineAddRequest) -> Result<EngineAddResult, CoreError>;

    /// Pauses an active torrent.
    async fn pause(&self, id: &EngineTorrentId) -> Result<(), CoreError>;

    /// Resumes a paused or errored torrent.
    async fn resume(&self, id: &EngineTorrentId) -> Result<(), CoreError>;

    /// Removes a torrent from the engine, optionally deleting files on disk.
    async fn remove(&self, id: &EngineTorrentId, delete_files: bool) -> Result<(), CoreError>;

    /// Triggers a full piece recheck for the torrent.
    async fn recheck(&self, id: &EngineTorrentId) -> Result<(), CoreError>;

    /// Updates selected files (non-`Skip` priorities are selected).
    async fn set_selected_files(
        &self,
        id: &EngineTorrentId,
        selected_indices: &[usize],
    ) -> Result<(), CoreError>;

    /// Updates global or per-torrent rate limits.
    async fn set_limits(&self, scope: LimitScope, limits: RateLimits) -> Result<(), CoreError>;

    /// Opens a seekable stream reader for `file_index` inside the torrent.
    async fn stream_reader(
        &self,
        id: &EngineTorrentId,
        file_index: usize,
    ) -> Result<Box<dyn StreamReader>, CoreError>;

    /// Returns the latest snapshot for one torrent.
    async fn snapshot(&self, id: &EngineTorrentId) -> Option<EngineTorrentSnapshot>;

    /// Returns connected peers for one torrent.
    async fn peers(&self, id: &EngineTorrentId) -> Vec<PeerInfo>;

    /// Returns tracker entries for one torrent.
    async fn trackers(&self, id: &EngineTorrentId) -> Vec<TrackerInfo>;

    /// Returns the count of known DHT nodes.
    async fn dht_nodes(&self) -> u32;

    /// Gracefully shuts down the engine (flushing resume state and sending stopped announces).
    async fn shutdown(&self) -> Result<(), CoreError>;
}

/// Shared handle to an [`Engine`] trait object.
pub type DynEngine = Arc<dyn Engine>;
