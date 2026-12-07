//! Shared wire protocol and serialization types for Bark Torrent.
//!
//! `bark-proto` is the single source of truth for IPC (JSON-RPC) and REST API
//! data structures shared across `bark-daemon`, `bark-webui`, and `bark-cli`.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use serde::{Deserialize, Serialize};

/// Current local IPC protocol version.
pub const PROTOCOL_VERSION: u32 = 1;

/// Minimum supported local IPC protocol version.
pub const MIN_PROTOCOL_VERSION: u32 = 1;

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
    }

    #[test]
    fn torrent_state_round_trip() {
        let state = TorrentState::FetchingMetadata;
        let json = serde_json::to_string(&state).unwrap();
        assert_eq!(json, "\"fetching-metadata\"");
        let parsed: TorrentState = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed, state);
    }
}
