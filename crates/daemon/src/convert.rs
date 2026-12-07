//! Conversions between `bark-core` domain types and `bark-proto` wire DTOs.

use base64::Engine as _;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use url::Url;

use bark_core::{
    AddOptions, AddOutcome, CoreError, EngineCapabilities, ErrorCode, Event, FileChange, FileEntry,
    FilePriority, ListQuery, NoticeLevel, PeerInfo, ProgressDelta, QueueMove, RateLimits, Selector,
    SessionSnapshot, SessionStats, SortDir, SortField, TorrentDetails, TorrentOptionsPatch,
    TorrentSource, TorrentState, TorrentSummary, TrackerEdit, TrackerInfo,
};
use bark_proto::{
    AddOptionsDto, AddOutcome as ProtoAddOutcome, EngineCapabilities as ProtoCapabilities,
    ErrorCode as ProtoErrorCode, ErrorPayload, Event as ProtoEvent, FileChange as ProtoFileChange,
    FileEntry as ProtoFileEntry, FilePriority as ProtoFilePriority, JsonRpcError,
    ListQuery as ProtoListQuery, NoticeLevel as ProtoNoticeLevel, PeerInfo as ProtoPeerInfo,
    ProgressDelta as ProtoProgressDelta, QueueMove as ProtoQueueMove,
    RateLimits as ProtoRateLimits, SelectorDto, SessionSnapshot as ProtoSnapshot,
    SessionStats as ProtoStats, SortDir as ProtoSortDir, SortField as ProtoSortField,
    TorrentDetails as ProtoDetails, TorrentOptionsPatch as ProtoOptionsPatch, TorrentSourceDto,
    TorrentState as ProtoState, TorrentSummary as ProtoSummary, TrackerInfo as ProtoTrackerInfo,
};

pub fn core_error_to_rpc(err: &CoreError) -> JsonRpcError {
    let code = core_error_code_to_proto(err.code());
    JsonRpcError {
        code: -32000 - i64::from(code.exit_code()),
        message: err.to_string(),
        data: Some(ErrorPayload {
            code,
            message: err.to_string(),
            hint: err.hint().map(str::to_owned),
        }),
    }
}

pub fn proto_error_payload(
    code: ProtoErrorCode,
    msg: impl Into<String>,
    hint: Option<String>,
) -> JsonRpcError {
    let message = msg.into();
    JsonRpcError {
        code: -32000 - i64::from(code.exit_code()),
        message: message.clone(),
        data: Some(ErrorPayload {
            code,
            message,
            hint,
        }),
    }
}

pub fn core_error_code_to_proto(c: ErrorCode) -> ProtoErrorCode {
    match c {
        ErrorCode::NotFound => ProtoErrorCode::NotFound,
        ErrorCode::InvalidInput => ProtoErrorCode::InvalidInput,
        ErrorCode::InvalidTorrent => ProtoErrorCode::InvalidTorrent,
        ErrorCode::Duplicate => ProtoErrorCode::Duplicate,
        ErrorCode::Io => ProtoErrorCode::Io,
        ErrorCode::DiskFull => ProtoErrorCode::DiskFull,
        ErrorCode::PermissionDenied => ProtoErrorCode::PermissionDenied,
        ErrorCode::Network => ProtoErrorCode::Network,
        ErrorCode::Unsupported => ProtoErrorCode::Unsupported,
        ErrorCode::Conflict => ProtoErrorCode::Conflict,
        ErrorCode::DaemonUnavailable => ProtoErrorCode::DaemonUnavailable,
        ErrorCode::ProtocolMismatch => ProtoErrorCode::ProtocolMismatch,
        ErrorCode::Unauthorized => ProtoErrorCode::Unauthorized,
        ErrorCode::Internal => ProtoErrorCode::Internal,
    }
}

pub fn capabilities_to_proto(c: EngineCapabilities) -> ProtoCapabilities {
    ProtoCapabilities {
        mse_encryption: c.mse_encryption,
        utp: c.utp,
        pex: c.pex,
        lsd: c.lsd,
        proxy_peers: c.proxy_peers,
        interface_bind: c.interface_bind,
        ip_filter: c.ip_filter,
        bittorrent_v2: c.bittorrent_v2,
        per_torrent_limits: c.per_torrent_limits,
    }
}

pub fn state_to_proto(s: TorrentState) -> ProtoState {
    match s {
        TorrentState::FetchingMetadata => ProtoState::FetchingMetadata,
        TorrentState::Queued => ProtoState::Queued,
        TorrentState::Checking => ProtoState::Checking,
        TorrentState::Downloading => ProtoState::Downloading,
        TorrentState::Seeding => ProtoState::Seeding,
        TorrentState::Paused => ProtoState::Paused,
        TorrentState::Completed => ProtoState::Completed,
        TorrentState::Moving => ProtoState::Moving,
        TorrentState::Error => ProtoState::Error,
    }
}

pub fn state_from_proto(s: ProtoState) -> TorrentState {
    match s {
        ProtoState::FetchingMetadata => TorrentState::FetchingMetadata,
        ProtoState::Queued => TorrentState::Queued,
        ProtoState::Checking => TorrentState::Checking,
        ProtoState::Downloading => TorrentState::Downloading,
        ProtoState::Seeding => TorrentState::Seeding,
        ProtoState::Paused => TorrentState::Paused,
        ProtoState::Completed => TorrentState::Completed,
        ProtoState::Moving => TorrentState::Moving,
        ProtoState::Error => TorrentState::Error,
    }
}

pub fn priority_to_proto(p: FilePriority) -> ProtoFilePriority {
    match p {
        FilePriority::Skip => ProtoFilePriority::Skip,
        FilePriority::Low => ProtoFilePriority::Low,
        FilePriority::Normal => ProtoFilePriority::Normal,
        FilePriority::High => ProtoFilePriority::High,
    }
}

pub fn priority_from_proto(p: ProtoFilePriority) -> FilePriority {
    match p {
        ProtoFilePriority::Skip => FilePriority::Skip,
        ProtoFilePriority::Low => FilePriority::Low,
        ProtoFilePriority::Normal => FilePriority::Normal,
        ProtoFilePriority::High => FilePriority::High,
    }
}

pub fn source_from_proto(src: TorrentSourceDto) -> Result<TorrentSource, CoreError> {
    match src {
        TorrentSourceDto::Magnet(m) => Ok(TorrentSource::Magnet(m)),
        TorrentSourceDto::File(p) => Ok(TorrentSource::File(p)),
        TorrentSourceDto::BytesBase64(b64) => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(b64.trim())
                .map_err(|e| CoreError::InvalidTorrent(format!("invalid base64 payload: {e}")))?;
            Ok(TorrentSource::Bytes(bytes))
        }
        TorrentSourceDto::Url(u) => {
            let parsed = Url::parse(&u)
                .map_err(|e| CoreError::InvalidInput(format!("invalid URL \"{u}\": {e}")))?;
            Ok(TorrentSource::Url(parsed))
        }
    }
}

pub fn add_options_from_proto(dto: AddOptionsDto) -> AddOptions {
    AddOptions {
        save_path: dto.save_path,
        paused: dto.paused,
        selected_files: dto.selected_files,
        sequential: dto.sequential,
        labels: dto.labels,
        category: dto.category,
        limits: dto.limits.map(limits_from_proto),
        skip_check: dto.skip_check,
        fail_on_duplicate: dto.fail_on_duplicate,
        source_tag: None,
    }
}

pub fn add_outcome_to_proto(o: AddOutcome) -> ProtoAddOutcome {
    ProtoAddOutcome {
        id: o.id,
        info_hash: o.info_hash,
        name: o.name,
        duplicate: o.duplicate,
    }
}

pub fn limits_from_proto(l: ProtoRateLimits) -> RateLimits {
    RateLimits {
        download_bps: l.download_bps,
        upload_bps: l.upload_bps,
    }
}

pub fn limits_to_proto(l: RateLimits) -> ProtoRateLimits {
    ProtoRateLimits {
        download_bps: l.download_bps,
        upload_bps: l.upload_bps,
    }
}

pub fn list_query_from_proto(q: ProtoListQuery) -> ListQuery {
    ListQuery {
        state: q.state.map(state_from_proto),
        label: q.label,
        filter: q.filter,
        sort: match q.sort {
            ProtoSortField::Id => SortField::Id,
            ProtoSortField::Name => SortField::Name,
            ProtoSortField::State => SortField::State,
            ProtoSortField::Progress => SortField::Progress,
            ProtoSortField::Size => SortField::Size,
            ProtoSortField::DownRate => SortField::DownRate,
            ProtoSortField::UpRate => SortField::UpRate,
            ProtoSortField::Ratio => SortField::Ratio,
            ProtoSortField::AddedAt => SortField::AddedAt,
        },
        sort_dir: match q.sort_dir {
            ProtoSortDir::Asc => SortDir::Asc,
            ProtoSortDir::Desc => SortDir::Desc,
        },
    }
}

pub fn selector_from_proto(s: SelectorDto) -> Selector {
    match s {
        SelectorDto::One(id) => Selector::One(id),
        SelectorDto::Many(ids) => Selector::Many(ids),
        SelectorDto::HashPrefix(p) => Selector::HashPrefix(p),
        SelectorDto::All => Selector::All,
        SelectorDto::Filter(q) => Selector::Filter(list_query_from_proto(q)),
    }
}

pub fn file_change_from_proto(c: ProtoFileChange) -> FileChange {
    FileChange {
        index: c.index,
        priority: priority_from_proto(c.priority),
    }
}

pub fn queue_move_from_proto(m: ProtoQueueMove) -> QueueMove {
    match m {
        ProtoQueueMove::Up => QueueMove::Up,
        ProtoQueueMove::Down => QueueMove::Down,
        ProtoQueueMove::Top => QueueMove::Top,
        ProtoQueueMove::Bottom => QueueMove::Bottom,
    }
}

pub fn options_patch_from_proto(p: ProtoOptionsPatch) -> TorrentOptionsPatch {
    TorrentOptionsPatch {
        name: p.name,
        sequential: p.sequential,
        limits: p.limits.map(limits_from_proto),
        ratio_goal: p.ratio_goal,
        seed_time_goal_secs: p.seed_time_goal_secs,
        add_labels: p.add_labels,
        remove_labels: p.remove_labels,
    }
}

pub fn summary_to_proto(s: TorrentSummary) -> ProtoSummary {
    ProtoSummary {
        id: s.id,
        info_hash: s.info_hash,
        name: s.name,
        state: state_to_proto(s.state),
        progress: s.progress,
        size: s.size,
        downloaded: s.downloaded,
        uploaded: s.uploaded,
        down_rate: s.down_rate,
        up_rate: s.up_rate,
        eta: s.eta_secs,
        ratio: s.ratio,
        peers: s.peers,
        seeds: s.seeds,
        labels: s.labels,
        category: s.category,
        queue_pos: s.queue_pos,
        added_at: format_unix_rfc3339(s.added_at),
        completed_at: s.completed_at.map(format_unix_rfc3339),
        error: s.error,
    }
}

pub fn details_to_proto(d: TorrentDetails) -> ProtoDetails {
    let summary = summary_to_proto(d.summary);
    ProtoDetails {
        id: summary.id,
        info_hash: summary.info_hash,
        name: summary.name,
        state: summary.state,
        progress: summary.progress,
        size: summary.size,
        downloaded: summary.downloaded,
        uploaded: summary.uploaded,
        down_rate: summary.down_rate,
        up_rate: summary.up_rate,
        eta: summary.eta,
        ratio: summary.ratio,
        peer_count: summary.peers,
        seeds: summary.seeds,
        labels: summary.labels,
        category: summary.category,
        queue_pos: summary.queue_pos,
        added_at: summary.added_at,
        completed_at: summary.completed_at,
        error: summary.error,
        save_path: d.save_path,
        piece_size: d.piece_size,
        pieces: d.piece_count,
        private: d.private,
        magnet: d.magnet,
        comment: d.comment,
        created_by: d.created_by,
        files: d.files.into_iter().map(file_to_proto).collect(),
        peers: d.peers.into_iter().map(peer_to_proto).collect(),
        trackers: d.trackers.into_iter().map(tracker_to_proto).collect(),
    }
}

fn file_to_proto(f: FileEntry) -> ProtoFileEntry {
    ProtoFileEntry {
        index: f.index,
        path: f.path,
        size: f.size,
        progress: f.progress,
        priority: priority_to_proto(f.priority),
    }
}

fn peer_to_proto(p: PeerInfo) -> ProtoPeerInfo {
    ProtoPeerInfo {
        addr: p.addr,
        client: p.client,
        flags: p.flags,
        progress: p.progress,
        down_rate: p.down_rate,
        up_rate: p.up_rate,
        source: p.source,
    }
}

fn tracker_to_proto(t: TrackerInfo) -> ProtoTrackerInfo {
    ProtoTrackerInfo {
        url: t.url,
        tier: t.tier,
        status: t.status,
        seeders: t.seeders,
        leechers: t.leechers,
        last_announce: t.last_announce,
        next_announce: t.next_announce,
        message: t.message,
    }
}

pub fn stats_to_proto(s: SessionStats) -> ProtoStats {
    ProtoStats {
        down_rate: s.down_rate,
        up_rate: s.up_rate,
        active: s.active,
        downloading: s.downloading,
        seeding: s.seeding,
        paused: s.paused,
        queued: s.queued,
        peers: s.peers,
        dht_nodes: s.dht_nodes,
        free_disk: s.free_disk,
        alt_speed: s.alt_speed_on,
        schedule_mode: s.schedule_mode,
        uptime: s.uptime,
    }
}

pub fn snapshot_to_proto(s: &SessionSnapshot) -> ProtoSnapshot {
    ProtoSnapshot {
        seq: s.seq,
        torrents: s.torrents.iter().cloned().map(summary_to_proto).collect(),
        stats: stats_to_proto(s.stats.clone()),
        config_version: s.config_version,
    }
}

pub fn event_to_proto(e: Event) -> ProtoEvent {
    match e {
        Event::Snapshot(snap) => ProtoEvent::Snapshot(snapshot_to_proto(&snap)),
        Event::TorrentAdded(sum) => ProtoEvent::TorrentAdded(summary_to_proto(sum)),
        Event::TorrentRemoved { id } => ProtoEvent::TorrentRemoved { id },
        Event::TorrentStateChanged { id, old, new } => ProtoEvent::TorrentStateChanged {
            id,
            old: state_to_proto(old),
            new: state_to_proto(new),
        },
        Event::TorrentProgress(deltas) => ProtoEvent::TorrentProgress(
            deltas
                .into_iter()
                .map(|d: ProgressDelta| ProtoProgressDelta {
                    id: d.id,
                    progress: d.progress,
                    down_rate: d.down_rate,
                    up_rate: d.up_rate,
                    eta_secs: d.eta_secs,
                    peers: d.peers,
                    seeds: d.seeds,
                    ratio: d.ratio,
                })
                .collect(),
        ),
        Event::TorrentMetadataReady {
            id,
            name,
            size,
            files,
        } => ProtoEvent::TorrentMetadataReady {
            id,
            name,
            size,
            files,
        },
        Event::TorrentCompleted { id } => ProtoEvent::TorrentCompleted { id },
        Event::TorrentError { id, kind, message } => ProtoEvent::TorrentError {
            id,
            kind: core_error_code_to_proto(kind),
            message,
        },
        Event::SessionStats(stats) => ProtoEvent::SessionStats(stats_to_proto(stats)),
        Event::LimitsChanged(l) => ProtoEvent::LimitsChanged(limits_to_proto(l)),
        Event::AltSpeedChanged(on) => ProtoEvent::AltSpeedChanged(on),
        Event::Notice { level, message } => ProtoEvent::Notice {
            level: match level {
                NoticeLevel::Info => ProtoNoticeLevel::Info,
                NoticeLevel::Success => ProtoNoticeLevel::Success,
                NoticeLevel::Warning => ProtoNoticeLevel::Warning,
                NoticeLevel::Error => ProtoNoticeLevel::Error,
            },
            message,
        },
        Event::DaemonShuttingDown => ProtoEvent::DaemonShuttingDown,
    }
}

pub fn tracker_edit_from_value(val: serde_json::Value) -> Result<TrackerEdit, CoreError> {
    if let Some(arr) = val.get("add").and_then(|v| v.as_array()) {
        let urls = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        return Ok(TrackerEdit::Add(urls));
    }
    if let Some(arr) = val.get("remove").and_then(|v| v.as_array()) {
        let urls = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        return Ok(TrackerEdit::Remove(urls));
    }
    if let Some(arr) = val.get("replace").and_then(|v| v.as_array()) {
        let urls = arr
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        return Ok(TrackerEdit::Replace(urls));
    }
    Err(CoreError::InvalidInput(
        "expected {add: [...]}, {remove: [...]}, or {replace: [...]}".to_owned(),
    ))
}

fn format_unix_rfc3339(ts: i64) -> String {
    OffsetDateTime::from_unix_timestamp(ts)
        .ok()
        .and_then(|dt| dt.format(&Rfc3339).ok())
        .unwrap_or_else(|| ts.to_string())
}
