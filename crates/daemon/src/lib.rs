//! Background daemon, local IPC server, and service lifecycle management for Bark Torrent.

#![forbid(unsafe_code)]

/// Re-exported protocol version supported by this daemon.
pub const PROTOCOL_VERSION: u32 = bark_proto::PROTOCOL_VERSION;

/// Returns whether the embedded Web UI feature is compiled into this daemon build.
#[must_use]
pub const fn has_webui() -> bool {
    cfg!(feature = "webui")
}

/// Returns the list of Cargo features enabled in `bark-daemon`.
#[must_use]
pub fn enabled_features() -> Vec<&'static str> {
    let mut features = Vec::new();
    if has_webui() {
        features.push("webui");
    }
    features
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_version_matches_proto() {
        assert_eq!(PROTOCOL_VERSION, bark_proto::PROTOCOL_VERSION);
    }
}
