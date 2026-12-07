//! Remote Web UI and REST API server for Bark Torrent.
//!
//! Will host the axum REST + WebSocket server and embedded Svelte frontend in Phase 3.

#![forbid(unsafe_code)]

/// Default bind address for the Web UI when enabled.
pub const DEFAULT_BIND_ADDR: &str = "127.0.0.1:8960";

/// Returns the crate version of `bark-webui`.
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bind_is_loopback() {
        assert!(DEFAULT_BIND_ADDR.starts_with("127.0.0.1:"));
    }
}
