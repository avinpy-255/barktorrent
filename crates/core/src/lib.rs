//! Core BitTorrent session, engine abstraction, and domain logic for Bark Torrent.
//!
//! `bark-core` has zero UI dependencies and isolates all torrent protocol
//! mechanics behind an [`Engine`] abstraction.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::path::PathBuf;
use thiserror::Error;

/// Version of the `bark-core` crate.
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Name of the default torrent engine backend.
pub const DEFAULT_ENGINE_NAME: &str = "librqbit";

/// Machine-readable error category for [`CoreError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreErrorCode {
    /// No torrent matched the supplied identifier or info hash.
    NotFound,
    /// Invalid argument, rate expression, or path.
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

/// Errors produced by `bark-core`.
#[derive(Debug, Error)]
pub enum CoreError {
    /// No torrent with the given identifier was found.
    #[error("torrent not found: {0}")]
    NotFound(String),

    /// Caller supplied an invalid input value.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// Malformed or oversized torrent metadata or magnet link.
    #[error("invalid torrent: {0}")]
    InvalidTorrent(String),

    /// Torrent already exists in the session.
    #[error("duplicate torrent: {0}")]
    Duplicate(String),

    /// Filesystem I/O error.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Target filesystem has insufficient space.
    #[error("disk full: {0}")]
    DiskFull(String),

    /// Path is outside `allowed_roots` or lacks permissions.
    #[error("permission denied: {0}")]
    PermissionDenied(String),

    /// Network or tracker failure.
    #[error("network error: {0}")]
    Network(String),

    /// Engine does not support the requested capability.
    #[error("unsupported by engine: {0}")]
    Unsupported(String),

    /// Operation conflicts with current state.
    #[error("state conflict: {0}")]
    Conflict(String),

    /// Unexpected internal bug.
    #[error("internal error: {0}")]
    Internal(String),
}

impl CoreError {
    /// Returns the stable machine-readable error code for this error.
    #[must_use]
    pub fn code(&self) -> CoreErrorCode {
        match self {
            Self::NotFound(_) => CoreErrorCode::NotFound,
            Self::InvalidInput(_) => CoreErrorCode::InvalidInput,
            Self::InvalidTorrent(_) => CoreErrorCode::InvalidTorrent,
            Self::Duplicate(_) => CoreErrorCode::Duplicate,
            Self::Io(_) => CoreErrorCode::Io,
            Self::DiskFull(_) => CoreErrorCode::DiskFull,
            Self::PermissionDenied(_) => CoreErrorCode::PermissionDenied,
            Self::Network(_) => CoreErrorCode::Network,
            Self::Unsupported(_) => CoreErrorCode::Unsupported,
            Self::Conflict(_) => CoreErrorCode::Conflict,
            Self::Internal(_) => CoreErrorCode::Internal,
        }
    }
}

/// Standard filesystem locations used by Bark Torrent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// Path to `config.toml`.
    pub config_file: PathBuf,
    /// Directory for SQLite state and engine resume data.
    pub data_dir: PathBuf,
    /// Directory for rotating log files.
    pub log_dir: PathBuf,
    /// Directory for RSS and IP filter caches.
    pub cache_dir: PathBuf,
    /// Default download directory.
    pub download_dir: PathBuf,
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
}

/// Abstraction over the underlying BitTorrent protocol engine.
///
/// The primary implementation wraps `librqbit`; unit tests use a `FakeEngine`.
pub trait Engine: Send + Sync + 'static {
    /// Returns the human-readable name of this engine backend.
    fn name(&self) -> &'static str;

    /// Reports which optional protocol features are supported by this backend.
    fn capabilities(&self) -> EngineCapabilities;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_error_maps_to_expected_code() {
        let err = CoreError::InvalidTorrent("bad bencode".to_owned());
        assert_eq!(err.code(), CoreErrorCode::InvalidTorrent);
    }
}
