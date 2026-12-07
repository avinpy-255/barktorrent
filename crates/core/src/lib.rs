//! Core BitTorrent session, engine abstraction, and domain logic for Bark Torrent.
//!
//! `bark-core` has zero UI dependencies and isolates all torrent protocol
//! mechanics behind an [`Engine`] abstraction.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod config;
pub mod engine_librqbit;
pub mod fake_engine;
pub mod paths;
pub mod sanitize;
pub mod session;
pub mod store;
pub mod types;
pub mod units;

use thiserror::Error;

pub use config::{Config, ConfigSetOutcome, LoadedConfig};
pub use engine_librqbit::LibrqbitEngine;
pub use fake_engine::FakeEngine;
pub use paths::{expand_tilde, shorten_home, AppPaths};
pub use sanitize::{
    check_allowed_root, sanitize_relative_path, validate_file_count, validate_torrent_bytes_len,
};
pub use session::Session;
pub use store::{NewStoredTorrent, Store, StoredTorrent};
pub use types::{
    AddOptions, AddOutcome, DynEngine, Engine, EngineAddRequest, EngineAddResult,
    EngineCapabilities, EngineTorrentId, EngineTorrentSnapshot, ErrorCode, Event, FileChange,
    FileEntry, FilePriority, LimitScope, ListQuery, NoticeLevel, PeerInfo, ProgressDelta,
    QueueMove, RateLimits, Selector, SequencedEvent, SessionSnapshot, SessionStats, SortDir,
    SortField, StreamReader, TorrentDetails, TorrentId, TorrentOptionsPatch, TorrentSource,
    TorrentState, TorrentSummary, TrackerEdit, TrackerInfo,
};
pub use units::{
    format_bytes, format_eta, format_rate, format_rate_limit, parse_duration_secs, parse_rate,
    UnitSystem,
};

/// Version of the `bark-core` crate.
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Name of the default torrent engine backend.
pub const DEFAULT_ENGINE_NAME: &str = "librqbit";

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
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::NotFound(_) => ErrorCode::NotFound,
            Self::InvalidInput(_) => ErrorCode::InvalidInput,
            Self::InvalidTorrent(_) => ErrorCode::InvalidTorrent,
            Self::Duplicate(_) => ErrorCode::Duplicate,
            Self::Io(_) => ErrorCode::Io,
            Self::DiskFull(_) => ErrorCode::DiskFull,
            Self::PermissionDenied(_) => ErrorCode::PermissionDenied,
            Self::Network(_) => ErrorCode::Network,
            Self::Unsupported(_) => ErrorCode::Unsupported,
            Self::Conflict(_) => ErrorCode::Conflict,
            Self::Internal(_) => ErrorCode::Internal,
        }
    }

    /// Returns a helpful remediation hint for the user when available (`NFR-24`).
    #[must_use]
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            Self::NotFound(_) => Some("Run `bark list` to check active torrent IDs."),
            Self::InvalidInput(_) => Some("Run with `--help` to verify argument syntax."),
            Self::InvalidTorrent(_) => {
                Some("Verify the .torrent file is intact or add using its magnet link.")
            }
            Self::DiskFull(_) => Some("Free disk space on the destination volume, then resume."),
            Self::PermissionDenied(_) => {
                Some("Add the target directory to `general.allowed_roots` in config.toml.")
            }
            Self::Network(_) => Some("Check your internet connection, VPN, or tracker URL."),
            Self::Unsupported(_) => {
                Some("Check `bark daemon status` for active engine capabilities.")
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_error_maps_to_expected_code() {
        let err = CoreError::InvalidTorrent("bad bencode".to_owned());
        assert_eq!(err.code(), ErrorCode::InvalidTorrent);
        assert!(err.hint().is_some());
    }
}
