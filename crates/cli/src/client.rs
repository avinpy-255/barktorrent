//! Client transport wrapper (`Daemon` IPC with auto-start vs `--embedded` in-process `Session`).

use std::path::{Path, PathBuf};
#[cfg(not(windows))]
use std::process::Stdio;
use std::time::Duration;

use bark_core::{
    AddOptions, AppPaths, Config, CoreError, FileChange, FilePriority, RateLimits, Session,
    TorrentId, TorrentOptionsPatch, TorrentSource, TrackerEdit,
};
use bark_daemon::convert::{
    add_options_from_proto, add_outcome_to_proto, core_error_code_to_proto, details_to_proto,
    file_change_from_proto, limits_from_proto, list_query_from_proto, options_patch_from_proto,
    queue_move_from_proto, selector_from_proto, source_from_proto, stats_to_proto,
    summary_to_proto,
};
use bark_daemon::ipc::{IpcClient, IpcClientError};
use bark_proto::{
    AddOutcome, BulkActionResult, BulkFailure, ErrorCode, FileChange as ProtoFileChange,
    ListQuery as ProtoListQuery, QueueMove as ProtoQueueMove, RateLimits as ProtoRateLimits,
    SelectorDto, SessionStats, TorrentAddParams, TorrentDetails, TorrentOptionsPatch as ProtoPatch,
    TorrentSourceDto, TorrentSummary,
};

/// Unified backend used by all CLI commands (`Daemon` IPC or `--embedded` `Session`).
pub enum Backend {
    Daemon(IpcClient),
    Embedded { session: Session },
}

/// Unified client error mapped cleanly to exit codes (`§12.5`).
#[derive(Debug, Clone)]
pub struct CliError {
    pub code: ErrorCode,
    pub message: String,
    pub cause: Option<String>,
    pub hint: Option<String>,
    pub exit_code: Option<u8>,
}

impl CliError {
    pub fn from_core(err: CoreError) -> Self {
        Self {
            code: core_error_code_to_proto(err.code()),
            message: err.to_string(),
            cause: None,
            hint: err.hint().map(str::to_owned),
            exit_code: None,
        }
    }

    pub fn from_ipc(err: IpcClientError) -> Self {
        Self {
            code: err.code,
            message: err.message,
            cause: None,
            hint: err.hint,
            exit_code: None,
        }
    }

    pub fn simple(code: ErrorCode, message: impl Into<String>, hint: Option<&str>) -> Self {
        Self {
            code,
            message: message.into(),
            cause: None,
            hint: hint.map(str::to_owned),
            exit_code: None,
        }
    }

    pub fn cancelled(message: impl Into<String>, hint: Option<&str>) -> Self {
        Self {
            code: ErrorCode::Conflict,
            message: message.into(),
            cause: None,
            hint: hint.map(str::to_owned),
            exit_code: Some(10),
        }
    }
}

impl Backend {
    /// Connects to a running daemon (auto-starting if allowed) or opens an `--embedded` session.
    pub async fn connect(
        paths: &AppPaths,
        config: &Config,
        embedded: bool,
        no_autostart: bool,
        config_override: Option<&Path>,
        socket_override: Option<&Path>,
    ) -> Result<Self, CliError> {
        if embedded {
            let session = Session::open(config.clone(), paths.clone())
                .await
                .map_err(CliError::from_core)?;
            return Ok(Self::Embedded { session });
        }

        if let Ok(client) = IpcClient::connect(&paths.socket_path, "bark-cli").await {
            return Ok(Self::Daemon(client));
        }

        if no_autostart {
            return Err(CliError::simple(
                ErrorCode::DaemonUnavailable,
                format!("daemon is not running at {}", paths.socket_path.display()),
                Some("Start it with `bark daemon start` or omit `--no-autostart`."),
            ));
        }

        spawn_detached_daemon(paths, config_override, socket_override)?;

        let client = wait_for_daemon_ready(&paths.socket_path, Duration::from_secs(10)).await?;
        Ok(Self::Daemon(client))
    }

    /// Cleanly closes an embedded session if running in `--embedded` mode.
    pub async fn finish(self) {
        if let Self::Embedded { session, .. } = self {
            let _ = session.shutdown().await;
        }
    }

    pub async fn add(
        &mut self,
        source: TorrentSourceDto,
        options: bark_proto::AddOptionsDto,
    ) -> Result<AddOutcome, CliError> {
        match self {
            Self::Daemon(c) => c
                .torrent_add(TorrentAddParams { source, options })
                .await
                .map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => {
                let src: TorrentSource = source_from_proto(source).map_err(CliError::from_core)?;
                let opts: AddOptions = add_options_from_proto(options);
                let out = session.add(src, opts).await.map_err(CliError::from_core)?;
                Ok(add_outcome_to_proto(out))
            }
        }
    }

    pub async fn list(&mut self, query: ProtoListQuery) -> Result<Vec<TorrentSummary>, CliError> {
        match self {
            Self::Daemon(c) => c.torrent_list(query).await.map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => {
                let items = session
                    .list(&list_query_from_proto(query))
                    .await
                    .map_err(CliError::from_core)?;
                Ok(items.into_iter().map(summary_to_proto).collect())
            }
        }
    }

    pub async fn get(&mut self, id: TorrentId) -> Result<TorrentDetails, CliError> {
        match self {
            Self::Daemon(c) => c.torrent_get(id).await.map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => {
                let d = session.get(id).await.map_err(CliError::from_core)?;
                Ok(details_to_proto(d))
            }
        }
    }

    pub async fn resolve_one(&mut self, sel: SelectorDto) -> Result<TorrentId, CliError> {
        match sel {
            SelectorDto::One(id) => Ok(id),
            SelectorDto::HashPrefix(prefix) => {
                let all = self.list(ProtoListQuery::default()).await?;
                let lower = prefix.to_ascii_lowercase();
                let matches: Vec<TorrentId> = all
                    .into_iter()
                    .filter(|t| t.info_hash.starts_with(&lower))
                    .map(|t| t.id)
                    .collect();
                match matches.len() {
                    0 => Err(CliError::simple(
                        ErrorCode::NotFound,
                        format!("no torrent matching hash prefix \"{prefix}\""),
                        Some("Run `bark list` to see active torrents."),
                    )),
                    1 => Ok(matches[0]),
                    _ => Err(CliError::simple(
                        ErrorCode::InvalidInput,
                        format!("ambiguous hash prefix \"{prefix}\" matches multiple torrents"),
                        Some("Provide a longer hex prefix or a numeric ID."),
                    )),
                }
            }
            _ => Err(CliError::simple(
                ErrorCode::InvalidInput,
                "this command expects a single torrent ID or hash prefix",
                None,
            )),
        }
    }

    pub async fn pause(&mut self, selector: SelectorDto) -> Result<BulkActionResult, CliError> {
        match self {
            Self::Daemon(c) => c
                .call("torrent.pause", serde_json::json!({ "selector": selector }))
                .await
                .map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => {
                let ids = session
                    .pause(selector_from_proto(selector))
                    .await
                    .map_err(CliError::from_core)?;
                Ok(BulkActionResult {
                    ok: true,
                    succeeded: ids,
                    failed: Vec::new(),
                })
            }
        }
    }

    pub async fn resume(
        &mut self,
        selector: SelectorDto,
        force: bool,
    ) -> Result<BulkActionResult, CliError> {
        match self {
            Self::Daemon(c) => c
                .call(
                    "torrent.resume",
                    serde_json::json!({ "selector": selector, "force": force }),
                )
                .await
                .map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => {
                let ids = session
                    .resume(selector_from_proto(selector), force)
                    .await
                    .map_err(CliError::from_core)?;
                Ok(BulkActionResult {
                    ok: true,
                    succeeded: ids,
                    failed: Vec::new(),
                })
            }
        }
    }

    pub async fn remove(
        &mut self,
        selector: SelectorDto,
        delete_files: bool,
    ) -> Result<BulkActionResult, CliError> {
        match self {
            Self::Daemon(c) => c
                .call(
                    "torrent.remove",
                    serde_json::json!({ "selector": selector, "delete_files": delete_files }),
                )
                .await
                .map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => {
                let ids = session
                    .remove(selector_from_proto(selector), delete_files)
                    .await
                    .map_err(CliError::from_core)?;
                Ok(BulkActionResult {
                    ok: true,
                    succeeded: ids,
                    failed: Vec::new(),
                })
            }
        }
    }

    pub async fn recheck(&mut self, selector: SelectorDto) -> Result<BulkActionResult, CliError> {
        match self {
            Self::Daemon(c) => c
                .call(
                    "torrent.recheck",
                    serde_json::json!({ "selector": selector }),
                )
                .await
                .map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => {
                let ids = session
                    .resolve_selector(selector_from_proto(selector))
                    .await
                    .map_err(CliError::from_core)?;
                let mut succeeded = Vec::new();
                let mut failed = Vec::new();
                for id in ids {
                    match session.recheck(bark_core::Selector::One(id)).await {
                        Ok(_) => succeeded.push(id),
                        Err(e) => failed.push(BulkFailure {
                            id,
                            code: core_error_code_to_proto(e.code()),
                            message: e.to_string(),
                        }),
                    }
                }
                Ok(BulkActionResult {
                    ok: failed.is_empty(),
                    succeeded,
                    failed,
                })
            }
        }
    }

    pub async fn move_storage(&mut self, id: TorrentId, dest: PathBuf) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => {
                let _: serde_json::Value = c
                    .call(
                        "torrent.move",
                        serde_json::json!({ "id": id, "dest": dest }),
                    )
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(())
            }
            Self::Embedded { session, .. } => session
                .move_storage(id, dest)
                .await
                .map_err(CliError::from_core),
        }
    }

    pub async fn set_files(
        &mut self,
        id: TorrentId,
        changes: Vec<ProtoFileChange>,
    ) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => {
                let _: serde_json::Value = c
                    .call(
                        "torrent.files.set",
                        serde_json::json!({ "id": id, "changes": changes }),
                    )
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(())
            }
            Self::Embedded { session, .. } => {
                let mapped: Vec<FileChange> =
                    changes.into_iter().map(file_change_from_proto).collect();
                session
                    .set_files(id, mapped)
                    .await
                    .map_err(CliError::from_core)
            }
        }
    }

    pub async fn set_options(&mut self, id: TorrentId, patch: ProtoPatch) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => {
                let _: serde_json::Value = c
                    .call(
                        "torrent.options.set",
                        serde_json::json!({ "id": id, "patch": patch }),
                    )
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(())
            }
            Self::Embedded { session, .. } => {
                let mapped: TorrentOptionsPatch = options_patch_from_proto(patch);
                session
                    .set_torrent_options(id, mapped)
                    .await
                    .map_err(CliError::from_core)
            }
        }
    }

    pub async fn queue_move(
        &mut self,
        id: TorrentId,
        direction: ProtoQueueMove,
    ) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => {
                let _: serde_json::Value = c
                    .call(
                        "torrent.queue.move",
                        serde_json::json!({ "id": id, "direction": direction }),
                    )
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(())
            }
            Self::Embedded { session, .. } => session
                .queue_move(id, queue_move_from_proto(direction))
                .await
                .map_err(CliError::from_core),
        }
    }

    pub async fn trackers_edit(
        &mut self,
        id: TorrentId,
        add: Option<Vec<String>>,
        remove: Option<Vec<String>>,
    ) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => {
                let body = if let Some(urls) = add {
                    serde_json::json!({ "id": id, "add": urls })
                } else {
                    serde_json::json!({ "id": id, "remove": remove.unwrap_or_default() })
                };
                let _: serde_json::Value = c
                    .call("torrent.trackers.edit", body)
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(())
            }
            Self::Embedded { session, .. } => {
                let edit = if let Some(urls) = add {
                    TrackerEdit::Add(urls)
                } else {
                    TrackerEdit::Remove(remove.unwrap_or_default())
                };
                session
                    .trackers_edit(id, edit)
                    .await
                    .map_err(CliError::from_core)
            }
        }
    }

    pub async fn stats(&mut self) -> Result<SessionStats, CliError> {
        match self {
            Self::Daemon(c) => c.session_stats().await.map_err(CliError::from_ipc),
            Self::Embedded { session, .. } => Ok(stats_to_proto(session.stats())),
        }
    }

    pub async fn set_global_limits(&mut self, limits: ProtoRateLimits) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => {
                let _: serde_json::Value = c
                    .call("session.limits.set", limits)
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(())
            }
            Self::Embedded { session, .. } => {
                let mapped: RateLimits = limits_from_proto(limits);
                session
                    .set_global_limits(mapped)
                    .await
                    .map_err(CliError::from_core)
            }
        }
    }

    pub async fn set_alt_speed(&mut self, on: bool) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => {
                let _: serde_json::Value = c
                    .call("session.altspeed.set", serde_json::json!({ "on": on }))
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(())
            }
            Self::Embedded { session, .. } => {
                session.set_alt_speed(on).await.map_err(CliError::from_core)
            }
        }
    }

    pub async fn config_set(
        &mut self,
        key: &str,
        value: &str,
        config_path: &Path,
    ) -> Result<bool, CliError> {
        match self {
            Self::Daemon(c) => {
                let res: serde_json::Value = c
                    .call(
                        "config.set",
                        serde_json::json!({ "key": key, "value": value }),
                    )
                    .await
                    .map_err(CliError::from_ipc)?;
                Ok(res
                    .get("restart_required")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false))
            }
            Self::Embedded { session, .. } => {
                let outcome = bark_core::config::set_config_key(config_path, key, value)
                    .map_err(CliError::from_core)?;
                let _ = session.reload_config_from_disk().await;
                Ok(outcome.restart_required)
            }
        }
    }

    pub async fn daemon_shutdown(&mut self) -> Result<(), CliError> {
        match self {
            Self::Daemon(c) => c.daemon_shutdown().await.map_err(CliError::from_ipc),
            Self::Embedded { .. } => Ok(()),
        }
    }
}

/// Polls `socket_path` until a `hello` handshake succeeds or `timeout` elapses.
pub async fn wait_for_daemon_ready(
    socket_path: &Path,
    timeout: Duration,
) -> Result<IpcClient, CliError> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(client) = IpcClient::connect(socket_path, "bark-cli").await {
            return Ok(client);
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(CliError::simple(
                ErrorCode::DaemonUnavailable,
                format!(
                    "timed out waiting {}s for daemon socket at {}",
                    timeout.as_secs(),
                    socket_path.display()
                ),
                Some("Check daemon logs with `bark daemon logs` or run `bark daemon run` to see startup errors."),
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Spawns `bark daemon run` in the background detached from stdin/stdout/stderr.
pub fn spawn_detached_daemon(
    paths: &AppPaths,
    config_override: Option<&Path>,
    socket_override: Option<&Path>,
) -> Result<(), CliError> {
    let exe = std::env::current_exe().map_err(|e| {
        CliError::simple(
            ErrorCode::Internal,
            format!("cannot resolve current executable path: {e}"),
            None,
        )
    })?;

    paths.ensure_dirs().map_err(CliError::from_core)?;
    let log_path = paths.log_dir.join("daemon.log");

    #[cfg(windows)]
    {
        let mut args: Vec<std::ffi::OsString> = Vec::new();
        if let Some(cfg) = config_override {
            args.push("--config".into());
            args.push(cfg.as_os_str().to_os_string());
        }
        if let Some(sock) = socket_override {
            args.push("--socket".into());
            args.push(sock.as_os_str().to_os_string());
        }
        args.push("daemon".into());
        args.push("run".into());
        args.push("--log-file".into());
        args.push(log_path.as_os_str().to_os_string());

        crate::win_spawn::spawn_detached(&exe, &args).map_err(|e| {
            CliError::simple(
                ErrorCode::DaemonUnavailable,
                format!("failed to spawn background daemon: {e}"),
                None,
            )
        })?;
        return Ok(());
    }

    #[cfg(not(windows))]
    {
        let log_file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path)
            .ok();

        let mut cmd = std::process::Command::new(exe);
        if let Some(cfg) = config_override {
            cmd.arg("--config").arg(cfg);
        }
        if let Some(sock) = socket_override {
            cmd.arg("--socket").arg(sock);
        }
        cmd.arg("daemon").arg("run");
        cmd.stdin(Stdio::null());
        match log_file {
            Some(f) => {
                let err_f = f.try_clone().ok();
                cmd.stdout(Stdio::from(f));
                if let Some(ef) = err_f {
                    cmd.stderr(Stdio::from(ef));
                } else {
                    cmd.stderr(Stdio::null());
                }
            }
            None => {
                cmd.stdout(Stdio::null());
                cmd.stderr(Stdio::null());
            }
        }

        cmd.spawn().map_err(|e| {
            CliError::simple(
                ErrorCode::DaemonUnavailable,
                format!("failed to spawn background daemon: {e}"),
                None,
            )
        })?;

        Ok(())
    }
}

/// Parses a `priority` CLI string (`skip`, `low`, `normal`, `high`).
pub fn parse_priority(raw: &str) -> Result<bark_proto::FilePriority, CoreError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "skip" | "off" => Ok(bark_proto::FilePriority::Skip),
        "low" => Ok(bark_proto::FilePriority::Low),
        "normal" | "norm" => Ok(bark_proto::FilePriority::Normal),
        "high" => Ok(bark_proto::FilePriority::High),
        _ => Err(CoreError::InvalidInput(format!(
            "unknown priority \"{raw}\": expected skip, low, normal, or high"
        ))),
    }
}

/// Converts core `FilePriority` (kept in sync with `bark-proto` via helper).
#[allow(dead_code)]
pub fn _priority_sync_check(p: FilePriority) -> bark_proto::FilePriority {
    match p {
        FilePriority::Skip => bark_proto::FilePriority::Skip,
        FilePriority::Low => bark_proto::FilePriority::Low,
        FilePriority::Normal => bark_proto::FilePriority::Normal,
        FilePriority::High => bark_proto::FilePriority::High,
    }
}
