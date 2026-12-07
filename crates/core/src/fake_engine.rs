//! Deterministic in-memory [`Engine`] implementation for unit and session tests (`§21.1`).

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;

use crate::{
    CoreError, Engine, EngineAddRequest, EngineAddResult, EngineCapabilities, EngineTorrentId,
    EngineTorrentSnapshot, FileEntry, FilePriority, LimitScope, PeerInfo, RateLimits, StreamReader,
    TorrentSource, TorrentState, TrackerInfo,
};

#[derive(Debug, Clone)]
struct FakeTorrent {
    snapshot: EngineTorrentSnapshot,
    selected_files: Vec<usize>,
    limits: RateLimits,
    rechecks: u32,
}

#[derive(Debug, Default)]
struct FakeState {
    next_num: u64,
    torrents: HashMap<String, FakeTorrent>,
    global_limits: RateLimits,
    dht_nodes: u32,
    shutdown_called: bool,
}

/// Deterministic mock [`Engine`] used in `bark-core` and daemon contract tests.
#[derive(Debug, Clone, Default)]
pub struct FakeEngine {
    inner: Arc<Mutex<FakeState>>,
    listen_port: Option<u16>,
}

impl FakeEngine {
    /// Creates a new empty `FakeEngine`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeState {
                dht_nodes: 42,
                ..Default::default()
            })),
            listen_port: Some(51413),
        }
    }

    /// Simulates download progress or completion for a torrent in tests.
    pub fn set_progress(
        &self,
        engine_id: &EngineTorrentId,
        downloaded: u64,
        uploaded: u64,
        down_rate: u64,
        up_rate: u64,
        finished: bool,
    ) {
        let mut st = self.inner.lock().unwrap();
        if let Some(t) = st.torrents.get_mut(&engine_id.0) {
            t.snapshot.downloaded_bytes = downloaded;
            t.snapshot.uploaded_bytes = uploaded;
            t.snapshot.down_rate = down_rate;
            t.snapshot.up_rate = up_rate;
            let total = t.snapshot.total_bytes.max(1);
            t.snapshot.progress = (downloaded as f32 / total as f32).clamp(0.0, 1.0);
            if finished {
                t.snapshot.progress = 1.0;
                t.snapshot.state = TorrentState::Seeding;
            }
        }
    }

    /// Simulates a torrent entering an error state (for example `disk-full`).
    pub fn set_error(
        &self,
        engine_id: &EngineTorrentId,
        code: crate::ErrorCode,
        message: impl Into<String>,
    ) {
        let mut st = self.inner.lock().unwrap();
        if let Some(t) = st.torrents.get_mut(&engine_id.0) {
            t.snapshot.state = TorrentState::Error;
            t.snapshot.error_code = Some(code);
            t.snapshot.error = Some(message.into());
        }
    }

    /// Returns the last global rate limits applied to the engine.
    #[must_use]
    pub fn global_limits(&self) -> RateLimits {
        self.inner.lock().unwrap().global_limits
    }

    /// Returns whether [`Engine::shutdown`] was invoked.
    #[must_use]
    pub fn was_shutdown(&self) -> bool {
        self.inner.lock().unwrap().shutdown_called
    }

    /// Seeds an orphan torrent directly in the engine (for startup reconciliation tests).
    pub fn seed_orphan(
        &self,
        info_hash: &str,
        name: &str,
        save_path: std::path::PathBuf,
        paused: bool,
    ) -> EngineTorrentId {
        let mut st = self.inner.lock().unwrap();
        st.next_num += 1;
        let eid = EngineTorrentId(format!("fake-{}", st.next_num));
        let snap = EngineTorrentSnapshot {
            engine_id: eid.clone(),
            info_hash: info_hash.to_ascii_lowercase(),
            name: name.to_owned(),
            state: if paused {
                TorrentState::Paused
            } else {
                TorrentState::Downloading
            },
            progress: 0.25,
            total_bytes: 1_000_000,
            downloaded_bytes: 250_000,
            uploaded_bytes: 0,
            down_rate: 0,
            up_rate: 0,
            eta_secs: None,
            peers: 0,
            seeds: 0,
            piece_size: 16_384,
            piece_count: 62,
            private: false,
            save_path,
            comment: None,
            created_by: Some("FakeEngine".to_owned()),
            files: vec![FileEntry {
                index: 0,
                path: name.to_owned(),
                size: 1_000_000,
                progress: 0.25,
                priority: FilePriority::Normal,
            }],
            error: None,
            error_code: None,
        };
        st.torrents.insert(
            eid.0.clone(),
            FakeTorrent {
                snapshot: snap,
                selected_files: vec![0],
                limits: RateLimits::default(),
                rechecks: 0,
            },
        );
        eid
    }
}

#[async_trait]
impl Engine for FakeEngine {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities {
            mse_encryption: false,
            utp: true,
            pex: true,
            lsd: true,
            proxy_peers: true,
            interface_bind: true,
            ip_filter: true,
            bittorrent_v2: false,
            per_torrent_limits: true,
        }
    }

    fn listen_port(&self) -> Option<u16> {
        self.listen_port
    }

    async fn list_torrents(&self) -> Vec<EngineTorrentSnapshot> {
        let st = self.inner.lock().unwrap();
        st.torrents.values().map(|t| t.snapshot.clone()).collect()
    }

    async fn add(&self, req: EngineAddRequest) -> Result<EngineAddResult, CoreError> {
        let mut st = self.inner.lock().unwrap();

        let (info_hash, name) = match &req.source {
            TorrentSource::Magnet(uri) => {
                let hash = extract_btih_hex(uri).ok_or_else(|| {
                    CoreError::InvalidTorrent("invalid magnet URI: missing btih".to_owned())
                })?;
                let dn = extract_dn(uri).unwrap_or_else(|| format!("magnet-{}", &hash[..8]));
                (hash, dn)
            }
            TorrentSource::File(p) => {
                let name = p
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "file.torrent".to_owned());
                let hash = pseudo_hash_from_str(&p.to_string_lossy());
                (hash, name)
            }
            TorrentSource::Bytes(b) => {
                if b.is_empty() {
                    return Err(CoreError::InvalidTorrent("empty torrent bytes".to_owned()));
                }
                let hash = pseudo_hash_from_bytes(b);
                let name = format!("bytes-{}", &hash[..8]);
                (hash, name)
            }
            TorrentSource::Url(u) => {
                let hash = pseudo_hash_from_str(u.as_str());
                let name = format!("url-{}", &hash[..8]);
                (hash, name)
            }
        };

        if let Some(existing) = st
            .torrents
            .values()
            .find(|t| t.snapshot.info_hash == info_hash)
        {
            return Ok(EngineAddResult {
                engine_id: existing.snapshot.engine_id.clone(),
                info_hash,
                name: existing.snapshot.name.clone(),
                save_path: existing.snapshot.save_path.clone(),
                duplicate: true,
            });
        }

        st.next_num += 1;
        let eid = EngineTorrentId(format!("fake-{}", st.next_num));
        let selected = req.selected_files.unwrap_or_else(|| vec![0]);

        let snap = EngineTorrentSnapshot {
            engine_id: eid.clone(),
            info_hash: info_hash.clone(),
            name: name.clone(),
            state: if req.paused {
                TorrentState::Paused
            } else {
                TorrentState::Downloading
            },
            progress: 0.0,
            total_bytes: 1_048_576,
            downloaded_bytes: 0,
            uploaded_bytes: 0,
            down_rate: 0,
            up_rate: 0,
            eta_secs: None,
            peers: 0,
            seeds: 0,
            piece_size: 16_384,
            piece_count: 64,
            private: false,
            save_path: req.save_path.clone(),
            comment: None,
            created_by: Some("FakeEngine".to_owned()),
            files: vec![FileEntry {
                index: 0,
                path: format!("{name}.bin"),
                size: 1_048_576,
                progress: 0.0,
                priority: if selected.contains(&0) {
                    FilePriority::Normal
                } else {
                    FilePriority::Skip
                },
            }],
            error: None,
            error_code: None,
        };

        st.torrents.insert(
            eid.0.clone(),
            FakeTorrent {
                snapshot: snap,
                selected_files: selected,
                limits: req.limits,
                rechecks: 0,
            },
        );

        Ok(EngineAddResult {
            engine_id: eid,
            info_hash,
            name,
            save_path: req.save_path,
            duplicate: false,
        })
    }

    async fn pause(&self, id: &EngineTorrentId) -> Result<(), CoreError> {
        let mut st = self.inner.lock().unwrap();
        let t = st
            .torrents
            .get_mut(&id.0)
            .ok_or_else(|| CoreError::NotFound(id.0.clone()))?;
        t.snapshot.state = TorrentState::Paused;
        t.snapshot.down_rate = 0;
        t.snapshot.up_rate = 0;
        Ok(())
    }

    async fn resume(&self, id: &EngineTorrentId) -> Result<(), CoreError> {
        let mut st = self.inner.lock().unwrap();
        let t = st
            .torrents
            .get_mut(&id.0)
            .ok_or_else(|| CoreError::NotFound(id.0.clone()))?;
        t.snapshot.error = None;
        t.snapshot.error_code = None;
        t.snapshot.state = if t.snapshot.progress >= 1.0 {
            TorrentState::Seeding
        } else {
            TorrentState::Downloading
        };
        Ok(())
    }

    async fn remove(&self, id: &EngineTorrentId, _delete_files: bool) -> Result<(), CoreError> {
        let mut st = self.inner.lock().unwrap();
        st.torrents
            .remove(&id.0)
            .ok_or_else(|| CoreError::NotFound(id.0.clone()))?;
        Ok(())
    }

    async fn recheck(&self, id: &EngineTorrentId) -> Result<(), CoreError> {
        let mut st = self.inner.lock().unwrap();
        let t = st
            .torrents
            .get_mut(&id.0)
            .ok_or_else(|| CoreError::NotFound(id.0.clone()))?;
        t.rechecks += 1;
        Ok(())
    }

    async fn set_selected_files(
        &self,
        id: &EngineTorrentId,
        selected_indices: &[usize],
    ) -> Result<(), CoreError> {
        let mut st = self.inner.lock().unwrap();
        let t = st
            .torrents
            .get_mut(&id.0)
            .ok_or_else(|| CoreError::NotFound(id.0.clone()))?;
        t.selected_files = selected_indices.to_vec();
        for f in &mut t.snapshot.files {
            f.priority = if selected_indices.contains(&f.index) {
                FilePriority::Normal
            } else {
                FilePriority::Skip
            };
        }
        Ok(())
    }

    async fn set_limits(&self, scope: LimitScope, limits: RateLimits) -> Result<(), CoreError> {
        let mut st = self.inner.lock().unwrap();
        match scope {
            LimitScope::Global => st.global_limits = limits,
            LimitScope::Torrent(eid) => {
                let t = st
                    .torrents
                    .get_mut(&eid.0)
                    .ok_or_else(|| CoreError::NotFound(eid.0.clone()))?;
                t.limits = limits;
            }
        }
        Ok(())
    }

    async fn stream_reader(
        &self,
        id: &EngineTorrentId,
        _file_index: usize,
    ) -> Result<Box<dyn StreamReader>, CoreError> {
        let st = self.inner.lock().unwrap();
        if !st.torrents.contains_key(&id.0) {
            return Err(CoreError::NotFound(id.0.clone()));
        }
        Ok(Box::new(Cursor::new(vec![0u8; 64])))
    }

    async fn snapshot(&self, id: &EngineTorrentId) -> Option<EngineTorrentSnapshot> {
        self.inner
            .lock()
            .unwrap()
            .torrents
            .get(&id.0)
            .map(|t| t.snapshot.clone())
    }

    async fn peers(&self, _id: &EngineTorrentId) -> Vec<PeerInfo> {
        Vec::new()
    }

    async fn trackers(&self, _id: &EngineTorrentId) -> Vec<TrackerInfo> {
        Vec::new()
    }

    async fn dht_nodes(&self) -> u32 {
        self.inner.lock().unwrap().dht_nodes
    }

    async fn shutdown(&self) -> Result<(), CoreError> {
        self.inner.lock().unwrap().shutdown_called = true;
        Ok(())
    }
}

fn extract_btih_hex(uri: &str) -> Option<String> {
    let idx = uri.find("urn:btih:")?;
    let rest = &uri[idx + "urn:btih:".len()..];
    let token = rest.split('&').next()?;
    if token.len() == 40 && token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(token.to_ascii_lowercase());
    }
    None
}

fn extract_dn(uri: &str) -> Option<String> {
    let query = uri.split('?').nth(1)?;
    for pair in query.split('&') {
        if let Some(val) = pair.strip_prefix("dn=") {
            return Some(val.replace('+', " "));
        }
    }
    None
}

fn pseudo_hash_from_str(s: &str) -> String {
    pseudo_hash_from_bytes(s.as_bytes())
}

fn pseudo_hash_from_bytes(bytes: &[u8]) -> String {
    let mut h = [0u8; 20];
    for (i, &b) in bytes.iter().enumerate() {
        h[i % 20] ^= b.wrapping_add((i as u8).wrapping_mul(31));
    }
    hex::encode(h)
}
