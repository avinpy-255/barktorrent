//! `librqbit` adapter implementing [`crate::Engine`] (`§5.6`, `§6.1`).

use std::collections::HashSet;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::sync::Arc;

use async_trait::async_trait;
use librqbit::limits::LimitsConfig as RqLimitsConfig;
use librqbit::{
    AddTorrent, AddTorrentOptions, AddTorrentResponse, ConnectionOptions, DhtSessionConfig,
    ListenerMode, ListenerOptions, ManagedTorrent, Session as RqSession,
    SessionOptions as RqSessionOptions, SessionPersistenceConfig, TorrentStatsState,
};

type RqTorrentHandle = Arc<ManagedTorrent>;

use crate::sanitize::{sanitize_relative_path, validate_file_count, validate_torrent_bytes_len};
use crate::units::parse_rate;
use crate::{
    AppPaths, Config, CoreError, Engine, EngineAddRequest, EngineAddResult, EngineCapabilities,
    EngineTorrentId, EngineTorrentSnapshot, ErrorCode, FileEntry, FilePriority, LimitScope,
    PeerInfo, RateLimits, StreamReader, TorrentSource, TorrentState, TrackerInfo,
};

/// BitTorrent engine backend powered by `librqbit` `9.1.0`.
pub struct LibrqbitEngine {
    session: Arc<RqSession>,
    listen_port: Option<u16>,
}

impl LibrqbitEngine {
    /// Opens a `librqbit` session configured from `cfg` and `paths`.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Internal`] or [`CoreError::Io`] if listeners, DHT,
    /// or session persistence fail to initialize.
    pub async fn open(cfg: &Config, paths: &AppPaths) -> Result<Self, CoreError> {
        let download_dir = cfg.resolved_download_dir();
        std::fs::create_dir_all(&download_dir)?;
        std::fs::create_dir_all(paths.engine_state_dir())?;

        let dl_bps = parse_rate(&cfg.limits.download)?.and_then(u64_to_nz_u32);
        let ul_bps = parse_rate(&cfg.limits.upload)?.and_then(u64_to_nz_u32);

        let ipv4_only = !cfg.network.ipv6;
        let bind_ip = if ipv4_only {
            std::net::IpAddr::V4(Ipv4Addr::UNSPECIFIED)
        } else {
            std::net::IpAddr::V6(Ipv6Addr::UNSPECIFIED)
        };
        let listen_addr = SocketAddr::new(bind_ip, cfg.network.port);

        let listen_mode = if cfg.network.utp {
            ListenerMode::TcpAndUtp
        } else {
            ListenerMode::TcpOnly
        };

        let proxy_url = build_proxy_url(cfg)?;

        let opts = RqSessionOptions {
            dht: cfg.network.dht.then(DhtSessionConfig::default),
            bind_device_name: (!cfg.network.interface.is_empty())
                .then(|| cfg.network.interface.clone()),
            disable_trackers: false,
            fastresume: true,
            persistence: Some(SessionPersistenceConfig::Json {
                folder: Some(paths.engine_state_dir()),
            }),
            listen: Some(ListenerOptions {
                mode: listen_mode,
                listen_addr,
                enable_upnp_port_forwarding: cfg.network.upnp,
                ipv4_only,
                ..Default::default()
            }),
            connect: Some(ConnectionOptions {
                proxy_url,
                enable_tcp: true,
                peer_opts: None,
            }),
            ratelimits: RqLimitsConfig {
                download_bps: dl_bps,
                upload_bps: ul_bps,
            },
            blocklist_url: (cfg.ipfilter.enabled && !cfg.ipfilter.path.is_empty())
                .then(|| format!("file://{}", cfg.ipfilter.path))
                .or_else(|| {
                    (cfg.ipfilter.enabled && !cfg.ipfilter.url.is_empty())
                        .then(|| cfg.ipfilter.url.clone())
                }),
            peer_limit: Some(cfg.limits.max_peers_torrent as usize),
            disable_local_service_discovery: !cfg.network.lsd,
            ipv4_only,
            client_name_and_version: Some(format!("BarkTorrent/{}", crate::CORE_VERSION)),
            ..Default::default()
        };

        let session = RqSession::new_with_opts(download_dir, opts)
            .await
            .map_err(|e| CoreError::Internal(format!("failed to start librqbit session: {e:#}")))?;

        let listen_port = session.listen_addr().map(|a| a.port());
        Ok(Self {
            session,
            listen_port,
        })
    }

    fn resolve_handle(&self, id: &EngineTorrentId) -> Result<RqTorrentHandle, CoreError> {
        let raw_id: usize =
            id.0.parse()
                .map_err(|_| CoreError::NotFound(format!("invalid engine torrent id {}", id.0)))?;
        self.session
            .get(librqbit::api::TorrentIdOrHash::Id(raw_id))
            .ok_or_else(|| CoreError::NotFound(format!("engine torrent {} not found", id.0)))
    }
}

#[async_trait]
impl Engine for LibrqbitEngine {
    fn name(&self) -> &'static str {
        "librqbit"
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
            per_torrent_limits: false,
        }
    }

    fn listen_port(&self) -> Option<u16> {
        self.listen_port
    }

    async fn list_torrents(&self) -> Vec<EngineTorrentSnapshot> {
        let handles: Vec<RqTorrentHandle> = self
            .session
            .with_torrents(|iter| iter.map(|(_, h)| h.clone()).collect());
        handles.iter().map(handle_to_snapshot).collect()
    }

    async fn add(&self, req: EngineAddRequest) -> Result<EngineAddResult, CoreError> {
        let owned_bytes: Option<Vec<u8>> = match &req.source {
            TorrentSource::File(path) => {
                let meta = std::fs::metadata(path)?;
                validate_torrent_bytes_len(meta.len() as usize)?;
                let bytes = std::fs::read(path)?;
                validate_torrent_bytes_len(bytes.len())?;
                Some(bytes)
            }
            TorrentSource::Bytes(bytes) => {
                validate_torrent_bytes_len(bytes.len())?;
                Some(bytes.clone())
            }
            TorrentSource::Magnet(uri) => {
                librqbit::Magnet::parse(uri)
                    .map_err(|e| CoreError::InvalidTorrent(format!("invalid magnet URI: {e:#}")))?;
                None
            }
            TorrentSource::Url(_) => None,
        };

        let add_arg = match (&req.source, owned_bytes) {
            (_, Some(bytes)) => AddTorrent::from_bytes(bytes),
            (TorrentSource::Magnet(uri), None) => AddTorrent::from_url(uri.as_str()),
            (TorrentSource::Url(url), None) => AddTorrent::from_url(url.as_str()),
            _ => unreachable!(),
        };

        let opts = AddTorrentOptions {
            paused: req.paused,
            only_files: req.selected_files.clone(),
            overwrite: true,
            output_folder: Some(req.save_path.to_string_lossy().into_owned()),
            ratelimits: RqLimitsConfig {
                download_bps: req.limits.download_bps.and_then(u64_to_nz_u32),
                upload_bps: req.limits.upload_bps.and_then(u64_to_nz_u32),
            },
            ..Default::default()
        };

        let resp = self
            .session
            .add_torrent(add_arg, Some(opts))
            .await
            .map_err(map_add_error)?;

        let (duplicate, handle) = match resp {
            AddTorrentResponse::AlreadyManaged(_, h) => (true, h),
            AddTorrentResponse::Added(_, h) => (false, h),
            AddTorrentResponse::ListOnly(_) => {
                return Err(CoreError::Internal(
                    "unexpected ListOnly response".to_owned(),
                ));
            }
        };

        // Enforce SEC-01 / SEC-02 on resolved metadata files if present.
        if let Ok(file_count) = handle.with_metadata(|m| m.file_infos.len()) {
            validate_file_count(file_count)?;
        }

        let snap = handle_to_snapshot(&handle);
        Ok(EngineAddResult {
            engine_id: snap.engine_id,
            info_hash: snap.info_hash,
            name: snap.name,
            save_path: snap.save_path,
            duplicate,
        })
    }

    async fn pause(&self, id: &EngineTorrentId) -> Result<(), CoreError> {
        let handle = self.resolve_handle(id)?;
        if handle.is_paused() {
            return Ok(());
        }
        self.session
            .pause(&handle)
            .await
            .map_err(|e| CoreError::Conflict(format!("could not pause torrent: {e:#}")))
    }

    async fn resume(&self, id: &EngineTorrentId) -> Result<(), CoreError> {
        let handle = self.resolve_handle(id)?;
        self.session
            .unpause(&handle)
            .await
            .map_err(|e| CoreError::Conflict(format!("could not resume torrent: {e:#}")))
    }

    async fn remove(&self, id: &EngineTorrentId, delete_files: bool) -> Result<(), CoreError> {
        let raw_id: usize =
            id.0.parse()
                .map_err(|_| CoreError::NotFound(format!("invalid engine torrent id {}", id.0)))?;
        self.session
            .delete(librqbit::api::TorrentIdOrHash::Id(raw_id), delete_files)
            .await
            .map_err(|e| CoreError::Io(std::io::Error::other(format!("{e:#}"))))
    }

    async fn recheck(&self, id: &EngineTorrentId) -> Result<(), CoreError> {
        let _handle = self.resolve_handle(id)?;
        Err(CoreError::Unsupported(
            "force recheck on a live torrent is not exposed directly by librqbit 9.1.0; remove without deleting files and re-add to recheck"
                .to_owned(),
        ))
    }

    async fn set_selected_files(
        &self,
        id: &EngineTorrentId,
        selected_indices: &[usize],
    ) -> Result<(), CoreError> {
        let handle = self.resolve_handle(id)?;
        let set: HashSet<usize> = selected_indices.iter().copied().collect();
        self.session
            .update_only_files(&handle, &set)
            .await
            .map_err(|e| CoreError::InvalidInput(format!("failed to update selected files: {e:#}")))
    }

    async fn set_limits(&self, scope: LimitScope, limits: RateLimits) -> Result<(), CoreError> {
        match scope {
            LimitScope::Global => {
                self.session
                    .ratelimits
                    .set_download_bps(limits.download_bps.and_then(u64_to_nz_u32));
                self.session
                    .ratelimits
                    .set_upload_bps(limits.upload_bps.and_then(u64_to_nz_u32));
                Ok(())
            }
            LimitScope::Torrent(_) => Err(CoreError::Unsupported(
                "runtime per-torrent rate limit updates are not exposed by librqbit 9.1.0"
                    .to_owned(),
            )),
        }
    }

    async fn stream_reader(
        &self,
        id: &EngineTorrentId,
        file_index: usize,
    ) -> Result<Box<dyn StreamReader>, CoreError> {
        let handle = self.resolve_handle(id)?;
        let stream = handle
            .stream(file_index)
            .await
            .map_err(|e| CoreError::InvalidInput(format!("cannot stream file: {e:#}")))?;
        Ok(Box::new(stream))
    }

    async fn snapshot(&self, id: &EngineTorrentId) -> Option<EngineTorrentSnapshot> {
        let handle = self.resolve_handle(id).ok()?;
        Some(handle_to_snapshot(&handle))
    }

    async fn peers(&self, id: &EngineTorrentId) -> Vec<PeerInfo> {
        let Ok(handle) = self.resolve_handle(id) else {
            return Vec::new();
        };
        let Some(live) = handle.live() else {
            return Vec::new();
        };
        let snap = live.per_peer_stats_snapshot(Default::default());
        snap.peers
            .into_iter()
            .map(|(addr, p)| {
                let mut flags = Vec::new();
                if p.state == "live" {
                    flags.push("live".to_owned());
                }
                PeerInfo {
                    addr: addr.to_string(),
                    client: None,
                    flags,
                    progress: 0.0,
                    down_rate: 0,
                    up_rate: 0,
                    source: "peer".to_owned(),
                }
            })
            .collect()
    }

    async fn trackers(&self, id: &EngineTorrentId) -> Vec<TrackerInfo> {
        let Ok(handle) = self.resolve_handle(id) else {
            return Vec::new();
        };
        handle
            .shared()
            .trackers
            .iter()
            .map(|u| TrackerInfo {
                url: u.to_string(),
                tier: 0,
                status: "configured".to_owned(),
                seeders: None,
                leechers: None,
                last_announce: None,
                next_announce: None,
                message: None,
            })
            .collect()
    }

    async fn dht_nodes(&self) -> u32 {
        self.session
            .get_dht()
            .map(|d| d.stats().routing_table_size as u32)
            .unwrap_or(0)
    }

    async fn shutdown(&self) -> Result<(), CoreError> {
        self.session.stop().await;
        Ok(())
    }
}

fn handle_to_snapshot(handle: &RqTorrentHandle) -> EngineTorrentSnapshot {
    let stats = handle.stats();
    let info_hash = handle.info_hash().as_string();
    let name = handle
        .name()
        .unwrap_or_else(|| format!("torrent-{}", &info_hash[..8.min(info_hash.len())]));
    let save_path = handle.output_folder().to_path_buf();

    let (down_rate, up_rate, peers, seeds) = if let Some(live) = &stats.live {
        let ps = &live.snapshot.peer_stats;
        (
            live.download_speed.as_bytes(),
            live.upload_speed.as_bytes(),
            ps.live,
            ps.live,
        )
    } else {
        (0, 0, 0, 0)
    };

    let progress = if stats.total_bytes == 0 {
        if stats.finished {
            1.0
        } else {
            0.0
        }
    } else {
        (stats.progress_bytes as f32 / stats.total_bytes as f32).clamp(0.0, 1.0)
    };

    let remaining = stats.total_bytes.saturating_sub(stats.progress_bytes);
    let eta_secs = if stats.finished {
        Some(0)
    } else {
        remaining.checked_div(down_rate)
    };

    let state = match stats.state {
        TorrentStatsState::Initializing { paused } => {
            if paused || handle.is_paused() {
                TorrentState::Paused
            } else {
                TorrentState::Checking
            }
        }
        TorrentStatsState::Paused => TorrentState::Paused,
        TorrentStatsState::Error => TorrentState::Error,
        TorrentStatsState::Live => {
            if stats.finished {
                TorrentState::Seeding
            } else {
                TorrentState::Downloading
            }
        }
    };

    let selected = handle.only_files();
    let files = handle
        .with_metadata(|m| {
            m.file_infos
                .iter()
                .enumerate()
                .map(|(index, fi)| {
                    let file_prog = stats.file_progress.get(index).copied().unwrap_or(0);
                    let pct = if fi.len == 0 {
                        1.0
                    } else {
                        (file_prog as f32 / fi.len as f32).clamp(0.0, 1.0)
                    };
                    let is_selected = selected.as_ref().is_none_or(|sel| sel.contains(&index));
                    let safe_rel = sanitize_relative_path(&save_path, &fi.relative_filename)
                        .unwrap_or_else(|_| PathBuf::from(format!("file-{index}")));
                    FileEntry {
                        index,
                        path: safe_rel.to_string_lossy().into_owned(),
                        size: fi.len,
                        progress: pct,
                        priority: if is_selected {
                            FilePriority::Normal
                        } else {
                            FilePriority::Skip
                        },
                    }
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let (piece_size, piece_count, private, comment, created_by) = handle
        .with_metadata(|m| {
            let lengths = m.lengths();
            (
                u64::from(lengths.default_piece_length()),
                lengths.total_pieces(),
                m.info.info().private,
                None,
                None,
            )
        })
        .unwrap_or((0, 0, false, None, None));

    let error_code = stats.error.as_deref().map(classify_engine_error);

    EngineTorrentSnapshot {
        engine_id: EngineTorrentId(handle.id().to_string()),
        info_hash,
        name,
        state,
        progress,
        total_bytes: stats.total_bytes,
        downloaded_bytes: stats.progress_bytes,
        uploaded_bytes: stats.uploaded_bytes,
        down_rate,
        up_rate,
        eta_secs,
        peers,
        seeds,
        piece_size,
        piece_count,
        private,
        save_path,
        comment,
        created_by,
        files,
        error: stats.error,
        error_code,
    }
}

fn build_proxy_url(cfg: &Config) -> Result<Option<String>, CoreError> {
    match cfg.proxy.proxy_type.as_str() {
        "none" | "" => Ok(None),
        "socks5" => {
            if cfg.proxy.host.is_empty() || cfg.proxy.port == 0 {
                return Err(CoreError::InvalidInput(
                    "proxy.host and proxy.port must be set when proxy.type = \"socks5\"".to_owned(),
                ));
            }
            if cfg.proxy.username.is_empty() {
                Ok(Some(format!(
                    "socks5h://{}:{}",
                    cfg.proxy.host, cfg.proxy.port
                )))
            } else {
                Ok(Some(format!(
                    "socks5h://{}:{}@{}:{}",
                    cfg.proxy.username, cfg.proxy.password, cfg.proxy.host, cfg.proxy.port
                )))
            }
        }
        "http" => Err(CoreError::Unsupported(
            "HTTP CONNECT peer proxy is not supported by librqbit 9.1.0; use socks5".to_owned(),
        )),
        other => Err(CoreError::InvalidInput(format!(
            "unknown proxy.type \"{other}\""
        ))),
    }
}

fn map_add_error(err: impl std::fmt::Display) -> CoreError {
    let msg = format!("{err:#}");
    let lower = msg.to_ascii_lowercase();
    if lower.contains("bencode") || lower.contains("magnet") || lower.contains("decoding torrent") {
        CoreError::InvalidTorrent(msg)
    } else if lower.contains("no space") || lower.contains("disk full") {
        CoreError::DiskFull(msg)
    } else if lower.contains("permission denied") {
        CoreError::PermissionDenied(msg)
    } else if lower.contains("http") || lower.contains("connect") || lower.contains("dns") {
        CoreError::Network(msg)
    } else {
        CoreError::InvalidTorrent(msg)
    }
}

fn classify_engine_error(msg: &str) -> ErrorCode {
    let lower = msg.to_ascii_lowercase();
    if lower.contains("no space") || lower.contains("enospc") || lower.contains("disk full") {
        ErrorCode::DiskFull
    } else if lower.contains("permission denied") {
        ErrorCode::PermissionDenied
    } else {
        ErrorCode::Io
    }
}

fn u64_to_nz_u32(val: u64) -> Option<NonZeroU32> {
    if val == 0 {
        None
    } else {
        NonZeroU32::new(val.min(u64::from(u32::MAX)) as u32)
    }
}
