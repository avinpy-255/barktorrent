//! Newline-delimited JSON-RPC 2.0 IPC server and client (`§8`).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{debug, warn};

use bark_core::{config::set_config_key, CoreError, Session};
use bark_proto::{
    AddOutcome, BulkActionResult, BulkFailure, DaemonStatus, ErrorCode, ErrorPayload,
    FileChange as ProtoFileChange, HelloParams, HelloResult, JsonRpcError, JsonRpcNotification,
    JsonRpcRequest, JsonRpcResponse, ListQuery as ProtoListQuery, QueueMove as ProtoQueueMove,
    RateLimits as ProtoRateLimits, SelectorDto, SessionSnapshot as ProtoSnapshot,
    SessionStats as ProtoStats, TorrentAddParams, TorrentDetails as ProtoDetails, TorrentId,
    TorrentOptionsPatch as ProtoOptionsPatch, TorrentSummary as ProtoSummary,
    MAX_IPC_MESSAGE_BYTES, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION,
};

use crate::convert::{
    add_options_from_proto, add_outcome_to_proto, capabilities_to_proto, core_error_code_to_proto,
    core_error_to_rpc, details_to_proto, event_to_proto, file_change_from_proto, limits_from_proto,
    list_query_from_proto, options_patch_from_proto, proto_error_payload, queue_move_from_proto,
    selector_from_proto, snapshot_to_proto, source_from_proto, stats_to_proto, summary_to_proto,
    tracker_edit_from_value,
};

/// Shared daemon context passed to IPC connection handlers.
pub struct IpcServerContext {
    /// Active torrent session.
    pub session: Session,
    /// Socket path exposed in `daemon.status`.
    pub socket_path: PathBuf,
    /// Daemon start timestamp for uptime reporting.
    pub started_at: Instant,
    /// Trigger channel to initiate graceful daemon shutdown.
    pub shutdown_tx: mpsc::Sender<()>,
}

/// Runs the local IPC listener for the current platform until `shutdown_rx` signals.
pub async fn serve_ipc(
    ctx: Arc<IpcServerContext>,
    shutdown_rx: oneshot::Receiver<()>,
) -> Result<(), CoreError> {
    #[cfg(unix)]
    {
        serve_unix(ctx, shutdown_rx).await
    }
    #[cfg(windows)]
    {
        serve_windows(ctx, shutdown_rx).await
    }
}

#[cfg(unix)]
async fn serve_unix(
    ctx: Arc<IpcServerContext>,
    mut shutdown_rx: oneshot::Receiver<()>,
) -> Result<(), CoreError> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use tokio::net::UnixListener;

    if let Some(parent) = ctx.socket_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
        }
    }

    if ctx.socket_path.exists() {
        std::fs::remove_file(&ctx.socket_path)?;
    }

    let listener = UnixListener::bind(&ctx.socket_path)?;
    std::fs::set_permissions(&ctx.socket_path, std::fs::Permissions::from_mode(0o600))?;
    let expected_uid = std::fs::metadata(&ctx.socket_path)?.uid();

    debug!(socket = %ctx.socket_path.display(), "IPC server listening");

    loop {
        tokio::select! {
            _ = &mut shutdown_rx => {
                debug!("IPC listener stopping");
                break;
            }
            accepted = listener.accept() => {
                let (stream, _) = match accepted {
                    Ok(v) => v,
                    Err(e) => {
                        warn!(error = %e, "IPC accept error");
                        continue;
                    }
                };

                // SEC-04: verify peer OS UID matches socket owner.
                match stream.peer_cred() {
                    Ok(cred) if cred.uid() == expected_uid => {}
                    Ok(cred) => {
                        warn!(peer_uid = cred.uid(), expected_uid, "rejected IPC connection from foreign UID");
                        continue;
                    }
                    Err(e) => {
                        warn!(error = %e, "failed to verify peer_cred on IPC socket");
                        continue;
                    }
                }

                let (r, w) = stream.into_split();
                let conn_ctx = ctx.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(r, w, conn_ctx).await {
                        debug!(error = %e, "IPC connection closed with error");
                    }
                });
            }
        }
    }

    if ctx.socket_path.exists() {
        let _ = std::fs::remove_file(&ctx.socket_path);
    }

    Ok(())
}

#[cfg(windows)]
async fn serve_windows(
    ctx: Arc<IpcServerContext>,
    mut shutdown_rx: oneshot::Receiver<()>,
) -> Result<(), CoreError> {
    use tokio::net::windows::named_pipe::ServerOptions;

    let pipe_name = ctx.socket_path.to_string_lossy().into_owned();
    let mut server = ServerOptions::new()
        .first_pipe_instance(true)
        .reject_remote_clients(true)
        .create(&pipe_name)?;

    debug!(pipe = %pipe_name, "Windows named pipe IPC server listening");

    loop {
        tokio::select! {
            _ = &mut shutdown_rx => {
                debug!("IPC named pipe listener stopping");
                break;
            }
            res = server.connect() => {
                if let Err(e) = res {
                    warn!(error = %e, "named pipe connect error");
                    let _ = server.disconnect();
                    continue;
                }
                let connected = server;
                server = ServerOptions::new()
                    .reject_remote_clients(true)
                    .create(&pipe_name)?;

                let (r, w) = tokio::io::split(connected);
                let conn_ctx = ctx.clone();
                tokio::spawn(async move {
                    if let Err(e) = handle_connection(r, w, conn_ctx).await {
                        debug!(error = %e, "IPC connection closed with error");
                    }
                });
            }
        }
    }

    Ok(())
}

async fn handle_connection<R, W>(
    read_half: R,
    write_half: W,
    ctx: Arc<IpcServerContext>,
) -> Result<(), CoreError>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let mut reader = BufReader::new(read_half);
    let (out_tx, mut out_rx) = mpsc::channel::<String>(256);

    let writer_task = tokio::spawn(async move {
        let mut writer = write_half;
        while let Some(mut line) = out_rx.recv().await {
            if !line.ends_with('\n') {
                line.push('\n');
            }
            if writer.write_all(line.as_bytes()).await.is_err() || writer.flush().await.is_err() {
                break;
            }
        }
    });

    let mut greeted = false;
    let mut event_task: Option<tokio::task::JoinHandle<()>> = None;
    let mut line_buf = String::new();

    loop {
        line_buf.clear();
        let n = reader.read_line(&mut line_buf).await?;
        if n == 0 {
            break;
        }
        if line_buf.len() > MAX_IPC_MESSAGE_BYTES {
            let err_resp = JsonRpcResponse {
                jsonrpc: "2.0".to_owned(),
                id: Value::Null,
                result: None,
                error: Some(proto_error_payload(
                    ErrorCode::InvalidInput,
                    "IPC message exceeds 16 MiB limit",
                    None,
                )),
            };
            let _ = out_tx
                .send(serde_json::to_string(&err_resp).unwrap_or_default())
                .await;
            break;
        }

        let trimmed = line_buf.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: JsonRpcRequest = match serde_json::from_str(trimmed) {
            Ok(r) => r,
            Err(e) => {
                let err_resp = JsonRpcResponse {
                    jsonrpc: "2.0".to_owned(),
                    id: Value::Null,
                    result: None,
                    error: Some(proto_error_payload(
                        ErrorCode::InvalidInput,
                        format!("malformed JSON-RPC request: {e}"),
                        None,
                    )),
                };
                let _ = out_tx
                    .send(serde_json::to_string(&err_resp).unwrap_or_default())
                    .await;
                continue;
            }
        };

        let req_id = req.id.clone().unwrap_or(Value::Null);

        if !greeted && req.method != "hello" {
            let resp = JsonRpcResponse {
                jsonrpc: "2.0".to_owned(),
                id: req_id,
                result: None,
                error: Some(proto_error_payload(
                    ErrorCode::ProtocolMismatch,
                    "first IPC call must be \"hello\"",
                    None,
                )),
            };
            let _ = out_tx
                .send(serde_json::to_string(&resp).unwrap_or_default())
                .await;
            continue;
        }

        if req.method == "hello" {
            let resp = match serde_json::from_value::<HelloParams>(req.params) {
                Ok(params) => {
                    if params.protocol < MIN_PROTOCOL_VERSION || params.protocol > PROTOCOL_VERSION
                    {
                        JsonRpcResponse {
                            jsonrpc: "2.0".to_owned(),
                            id: req_id,
                            result: None,
                            error: Some(proto_error_payload(
                                ErrorCode::ProtocolMismatch,
                                format!(
                                    "protocol {} is incompatible with daemon [{MIN_PROTOCOL_VERSION}..={PROTOCOL_VERSION}]",
                                    params.protocol
                                ),
                                Some("Run `bark daemon restart` to upgrade the daemon.".to_owned()),
                            )),
                        }
                    } else {
                        greeted = true;
                        let result = HelloResult {
                            daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
                            protocol: PROTOCOL_VERSION,
                            min_protocol: MIN_PROTOCOL_VERSION,
                            capabilities: capabilities_to_proto(ctx.session.capabilities()),
                        };
                        JsonRpcResponse {
                            jsonrpc: "2.0".to_owned(),
                            id: req_id,
                            result: Some(serde_json::to_value(result).unwrap_or(Value::Null)),
                            error: None,
                        }
                    }
                }
                Err(e) => JsonRpcResponse {
                    jsonrpc: "2.0".to_owned(),
                    id: req_id,
                    result: None,
                    error: Some(proto_error_payload(
                        ErrorCode::InvalidInput,
                        format!("invalid hello params: {e}"),
                        None,
                    )),
                },
            };
            let _ = out_tx
                .send(serde_json::to_string(&resp).unwrap_or_default())
                .await;
            continue;
        }

        if req.method == "events.subscribe" {
            if let Some(prev) = event_task.take() {
                prev.abort();
            }
            let ev_session = ctx.session.clone();
            let ev_tx = out_tx.clone();
            let initial = snapshot_to_proto(&ev_session.snapshot());
            let resp = JsonRpcResponse {
                jsonrpc: "2.0".to_owned(),
                id: req_id,
                result: Some(serde_json::to_value(&initial).unwrap_or(Value::Null)),
                error: None,
            };
            let _ = out_tx
                .send(serde_json::to_string(&resp).unwrap_or_default())
                .await;

            event_task = Some(tokio::spawn(async move {
                let mut rx = ev_session.subscribe();
                loop {
                    match rx.recv().await {
                        Ok(seq_ev) => {
                            let notif = JsonRpcNotification {
                                jsonrpc: "2.0".to_owned(),
                                method: "event".to_owned(),
                                params: serde_json::json!({
                                    "seq": seq_ev.seq,
                                    "event": event_to_proto(seq_ev.event),
                                }),
                            };
                            if let Ok(line) = serde_json::to_string(&notif) {
                                if ev_tx.send(line).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            // §7.4: resynchronize slow subscriber with a fresh Snapshot.
                            let snap = snapshot_to_proto(&ev_session.snapshot());
                            let notif = JsonRpcNotification {
                                jsonrpc: "2.0".to_owned(),
                                method: "event".to_owned(),
                                params: serde_json::json!({
                                    "seq": snap.seq,
                                    "event": bark_proto::Event::Snapshot(snap),
                                }),
                            };
                            if let Ok(line) = serde_json::to_string(&notif) {
                                if ev_tx.send(line).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }));
            continue;
        }

        if req.method == "events.unsubscribe" {
            if let Some(prev) = event_task.take() {
                prev.abort();
            }
            let resp = JsonRpcResponse {
                jsonrpc: "2.0".to_owned(),
                id: req_id,
                result: Some(Value::Null),
                error: None,
            };
            let _ = out_tx
                .send(serde_json::to_string(&resp).unwrap_or_default())
                .await;
            continue;
        }

        let resp = match dispatch_method(&ctx, &req.method, req.params).await {
            Ok(result) => JsonRpcResponse {
                jsonrpc: "2.0".to_owned(),
                id: req_id,
                result: Some(result),
                error: None,
            },
            Err(err) => JsonRpcResponse {
                jsonrpc: "2.0".to_owned(),
                id: req_id,
                result: None,
                error: Some(err),
            },
        };
        if let Ok(line) = serde_json::to_string(&resp) {
            if out_tx.send(line).await.is_err() {
                break;
            }
        }
    }

    if let Some(prev) = event_task.take() {
        prev.abort();
    }
    drop(out_tx);
    let _ = writer_task.await;
    Ok(())
}

async fn dispatch_method(
    ctx: &Arc<IpcServerContext>,
    method: &str,
    params: Value,
) -> Result<Value, JsonRpcError> {
    match method {
        "torrent.add" => {
            let p: TorrentAddParams = parse_params(params)?;
            let src = source_from_proto(p.source).map_err(|e| core_error_to_rpc(&e))?;
            let opts = add_options_from_proto(p.options);
            let out = ctx
                .session
                .add(src, opts)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            to_json_val(add_outcome_to_proto(out))
        }
        "torrent.list" => {
            let q: ProtoListQuery = if params.is_null() {
                ProtoListQuery::default()
            } else {
                parse_params(params)?
            };
            let items = ctx
                .session
                .list(&list_query_from_proto(q))
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            let mapped: Vec<ProtoSummary> = items.into_iter().map(summary_to_proto).collect();
            to_json_val(mapped)
        }
        "torrent.get" => {
            let id: TorrentId = parse_field(params, "id")?;
            let details = ctx
                .session
                .get(id)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            to_json_val(details_to_proto(details))
        }
        "torrent.pause" => {
            let sel: SelectorDto = parse_field(params, "selector")?;
            let ids = ctx
                .session
                .pause(selector_from_proto(sel))
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            to_json_val(BulkActionResult {
                ok: true,
                succeeded: ids,
                failed: Vec::new(),
            })
        }
        "torrent.resume" => {
            let sel: SelectorDto = parse_field(params.clone(), "selector")?;
            let force = params
                .get("force")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let ids = ctx
                .session
                .resume(selector_from_proto(sel), force)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            to_json_val(BulkActionResult {
                ok: true,
                succeeded: ids,
                failed: Vec::new(),
            })
        }
        "torrent.remove" => {
            let sel: SelectorDto = parse_field(params.clone(), "selector")?;
            let delete_files = params
                .get("delete_files")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let ids = ctx
                .session
                .remove(selector_from_proto(sel), delete_files)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            to_json_val(BulkActionResult {
                ok: true,
                succeeded: ids,
                failed: Vec::new(),
            })
        }
        "torrent.recheck" => {
            let sel: SelectorDto = parse_field(params, "selector")?;
            let ids = ctx
                .session
                .resolve_selector(selector_from_proto(sel))
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            let mut succeeded = Vec::new();
            let mut failed = Vec::new();
            for id in ids {
                match ctx.session.recheck(bark_core::Selector::One(id)).await {
                    Ok(_) => succeeded.push(id),
                    Err(e) => failed.push(BulkFailure {
                        id,
                        code: core_error_code_to_proto(e.code()),
                        message: e.to_string(),
                    }),
                }
            }
            to_json_val(BulkActionResult {
                ok: failed.is_empty(),
                succeeded,
                failed,
            })
        }
        "torrent.move" => {
            let id: TorrentId = parse_field(params.clone(), "id")?;
            let dest: PathBuf = parse_field(params, "dest")?;
            ctx.session
                .move_storage(id, dest)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            Ok(Value::Null)
        }
        "torrent.files.set" => {
            let id: TorrentId = parse_field(params.clone(), "id")?;
            let changes: Vec<ProtoFileChange> = parse_field(params, "changes")?;
            let mapped = changes.into_iter().map(file_change_from_proto).collect();
            ctx.session
                .set_files(id, mapped)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            Ok(Value::Null)
        }
        "torrent.options.set" => {
            let id: TorrentId = parse_field(params.clone(), "id")?;
            let patch: ProtoOptionsPatch = parse_field(params, "patch")?;
            ctx.session
                .set_torrent_options(id, options_patch_from_proto(patch))
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            Ok(Value::Null)
        }
        "torrent.queue.move" => {
            let id: TorrentId = parse_field(params.clone(), "id")?;
            let mv: ProtoQueueMove = parse_field(params, "direction")?;
            ctx.session
                .queue_move(id, queue_move_from_proto(mv))
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            Ok(Value::Null)
        }
        "torrent.trackers.edit" => {
            let id: TorrentId = parse_field(params.clone(), "id")?;
            let edit = tracker_edit_from_value(params).map_err(|e| core_error_to_rpc(&e))?;
            ctx.session
                .trackers_edit(id, edit)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            Ok(Value::Null)
        }
        "session.stats" => {
            let stats = ctx.session.stats();
            to_json_val(stats_to_proto(stats))
        }
        "session.limits.set" => {
            let limits: ProtoRateLimits = parse_params(params)?;
            ctx.session
                .set_global_limits(limits_from_proto(limits))
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            Ok(Value::Null)
        }
        "session.altspeed.set" => {
            let on: bool = if let Some(b) = params.as_bool() {
                b
            } else {
                parse_field(params, "on")?
            };
            ctx.session
                .set_alt_speed(on)
                .await
                .map_err(|e| core_error_to_rpc(&e))?;
            Ok(Value::Null)
        }
        "config.get" => {
            let key = params.get("key").and_then(Value::as_str);
            let cfg = ctx.session.config();
            if let Some(k) = key {
                let val = cfg.get_key_json(k).map_err(|e| core_error_to_rpc(&e))?;
                Ok(val)
            } else {
                to_json_val(cfg.redacted())
            }
        }
        "config.set" => {
            let key: String = parse_field(params.clone(), "key")?;
            let value: String = parse_field(params, "value")?;
            let cfg_path = &ctx.session.paths().config_file;
            let outcome =
                set_config_key(cfg_path, &key, &value).map_err(|e| core_error_to_rpc(&e))?;
            let _ = ctx.session.reload_config_from_disk().await;
            Ok(serde_json::json!({
                "key": outcome.key,
                "restart_required": outcome.restart_required,
            }))
        }
        "daemon.status" => {
            let snap = ctx.session.snapshot();
            let cfg = ctx.session.config();
            let status = DaemonStatus {
                version: env!("CARGO_PKG_VERSION").to_owned(),
                pid: std::process::id(),
                uptime_secs: ctx.started_at.elapsed().as_secs(),
                socket_path: ctx.socket_path.clone(),
                data_dir: ctx.session.paths().data_dir.clone(),
                download_dir: cfg.resolved_download_dir(),
                torrent_count: snap.torrents.len(),
                listen_port: ctx.session.listen_port(),
                webui_url: if cfg.webui.enabled {
                    Some(format!("http://{}", cfg.webui.bind))
                } else {
                    None
                },
                capabilities: capabilities_to_proto(ctx.session.capabilities()),
            };
            to_json_val(status)
        }
        "daemon.shutdown" => {
            let _ = ctx.shutdown_tx.send(()).await;
            Ok(Value::Null)
        }
        other => Err(proto_error_payload(
            ErrorCode::InvalidInput,
            format!("unknown IPC method \"{other}\""),
            None,
        )),
    }
}

fn parse_params<T: DeserializeOwned>(params: Value) -> Result<T, JsonRpcError> {
    serde_json::from_value(params).map_err(|e| {
        proto_error_payload(
            ErrorCode::InvalidInput,
            format!("invalid RPC parameters: {e}"),
            None,
        )
    })
}

fn parse_field<T: DeserializeOwned>(params: Value, field: &str) -> Result<T, JsonRpcError> {
    let val = params.get(field).cloned().ok_or_else(|| {
        proto_error_payload(
            ErrorCode::InvalidInput,
            format!("missing required field \"{field}\""),
            None,
        )
    })?;
    parse_params(val)
}

fn to_json_val<T: Serialize>(v: T) -> Result<Value, JsonRpcError> {
    serde_json::to_value(v).map_err(|e| {
        proto_error_payload(
            ErrorCode::Internal,
            format!("response serialization failed: {e}"),
            None,
        )
    })
}

/// Async JSON-RPC client for talking to `bark daemon` over the local socket or named pipe.
pub struct IpcClient {
    reader: BufReader<Box<dyn AsyncRead + Send + Unpin>>,
    writer: Box<dyn AsyncWrite + Send + Unpin>,
    next_id: u64,
    daemon_info: HelloResult,
}

impl IpcClient {
    /// Connects to `socket_path` and completes the `hello` handshake.
    pub async fn connect(socket_path: &Path, client_name: &str) -> Result<Self, IpcClientError> {
        #[cfg(unix)]
        let (reader_box, writer_box): (
            Box<dyn AsyncRead + Send + Unpin>,
            Box<dyn AsyncWrite + Send + Unpin>,
        ) = {
            let stream = tokio::net::UnixStream::connect(socket_path)
                .await
                .map_err(|e| IpcClientError {
                    code: ErrorCode::DaemonUnavailable,
                    message: format!(
                        "could not connect to daemon at {}: {e}",
                        socket_path.display()
                    ),
                    hint: Some(
                        "Start the daemon with `bark daemon start` or omit `--no-autostart`."
                            .to_owned(),
                    ),
                })?;
            let (r, w) = stream.into_split();
            (Box::new(r), Box::new(w))
        };

        #[cfg(windows)]
        let (reader_box, writer_box): (
            Box<dyn AsyncRead + Send + Unpin>,
            Box<dyn AsyncWrite + Send + Unpin>,
        ) = {
            use tokio::net::windows::named_pipe::ClientOptions;
            let mut attempts = 0u8;
            let pipe = loop {
                match ClientOptions::new().open(socket_path) {
                    Ok(p) => break p,
                    Err(e) if e.raw_os_error() == Some(231) && attempts < 25 => {
                        attempts += 1;
                        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                    }
                    Err(e) => {
                        return Err(IpcClientError {
                            code: ErrorCode::DaemonUnavailable,
                            message: format!(
                                "could not connect to daemon pipe at {}: {e}",
                                socket_path.display()
                            ),
                            hint: Some(
                                "Start the daemon with `bark daemon start` or omit `--no-autostart`."
                                    .to_owned(),
                            ),
                        });
                    }
                }
            };
            let (r, w) = tokio::io::split(pipe);
            (Box::new(r), Box::new(w))
        };

        let mut client = Self {
            reader: BufReader::new(reader_box),
            writer: writer_box,
            next_id: 1,
            daemon_info: HelloResult {
                daemon_version: String::new(),
                protocol: PROTOCOL_VERSION,
                min_protocol: MIN_PROTOCOL_VERSION,
                capabilities: Default::default(),
            },
        };

        let info: HelloResult = client
            .call(
                "hello",
                HelloParams {
                    client: client_name.to_owned(),
                    version: env!("CARGO_PKG_VERSION").to_owned(),
                    protocol: PROTOCOL_VERSION,
                },
            )
            .await?;
        client.daemon_info = info;
        Ok(client)
    }

    /// Returns daemon handshake metadata.
    #[must_use]
    pub fn daemon_info(&self) -> &HelloResult {
        &self.daemon_info
    }

    /// Performs a typed JSON-RPC call.
    pub async fn call<P: Serialize, R: DeserializeOwned>(
        &mut self,
        method: &str,
        params: P,
    ) -> Result<R, IpcClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let req = JsonRpcRequest {
            jsonrpc: "2.0".to_owned(),
            id: Some(Value::from(id)),
            method: method.to_owned(),
            params: serde_json::to_value(params).map_err(|e| IpcClientError {
                code: ErrorCode::Internal,
                message: e.to_string(),
                hint: None,
            })?,
        };
        let mut line = serde_json::to_string(&req).map_err(|e| IpcClientError {
            code: ErrorCode::Internal,
            message: e.to_string(),
            hint: None,
        })?;
        line.push('\n');
        self.writer
            .write_all(line.as_bytes())
            .await
            .map_err(|e| IpcClientError {
                code: ErrorCode::DaemonUnavailable,
                message: format!("IPC write error: {e}"),
                hint: None,
            })?;
        self.writer.flush().await.map_err(|e| IpcClientError {
            code: ErrorCode::DaemonUnavailable,
            message: format!("IPC flush error: {e}"),
            hint: None,
        })?;

        let mut resp_line = String::new();
        let read_res = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            self.reader.read_line(&mut resp_line),
        )
        .await
        .map_err(|_| IpcClientError {
            code: ErrorCode::DaemonUnavailable,
            message: format!("IPC call `{method}` timed out after 30s"),
            hint: None,
        })?;
        let n = read_res.map_err(|e| IpcClientError {
            code: ErrorCode::DaemonUnavailable,
            message: format!("IPC read error: {e}"),
            hint: None,
        })?;
        if n == 0 {
            return Err(IpcClientError {
                code: ErrorCode::DaemonUnavailable,
                message: "daemon closed IPC connection".to_owned(),
                hint: None,
            });
        }

        let resp: JsonRpcResponse =
            serde_json::from_str(resp_line.trim()).map_err(|e| IpcClientError {
                code: ErrorCode::Internal,
                message: format!("invalid JSON-RPC response: {e}"),
                hint: None,
            })?;

        if let Some(err) = resp.error {
            if let Some(data) = err.data {
                return Err(IpcClientError {
                    code: data.code,
                    message: data.message,
                    hint: data.hint,
                });
            }
            return Err(IpcClientError {
                code: ErrorCode::Internal,
                message: err.message,
                hint: None,
            });
        }

        let val = resp.result.unwrap_or(Value::Null);
        serde_json::from_value(val).map_err(|e| IpcClientError {
            code: ErrorCode::Internal,
            message: format!("failed to decode response for {method}: {e}"),
            hint: None,
        })
    }

    /// Subscribes to daemon events and returns the initial snapshot plus an event receiver.
    pub async fn subscribe(
        mut self,
    ) -> Result<(ProtoSnapshot, mpsc::Receiver<bark_proto::Event>), IpcClientError> {
        let initial: ProtoSnapshot = self.call("events.subscribe", Value::Null).await?;
        let (tx, rx) = mpsc::channel(256);
        let mut reader = self.reader;

        tokio::spawn(async move {
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Ok(notif) = serde_json::from_str::<JsonRpcNotification>(line.trim())
                        {
                            if notif.method == "event" {
                                if let Some(ev_val) = notif.params.get("event").cloned() {
                                    if let Ok(ev) =
                                        serde_json::from_value::<bark_proto::Event>(ev_val)
                                    {
                                        if tx.send(ev).await.is_err() {
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        });

        Ok((initial, rx))
    }

    /// Convenience wrapper for `torrent.add`.
    pub async fn torrent_add(
        &mut self,
        params: TorrentAddParams,
    ) -> Result<AddOutcome, IpcClientError> {
        self.call("torrent.add", params).await
    }

    /// Convenience wrapper for `torrent.list`.
    pub async fn torrent_list(
        &mut self,
        query: ProtoListQuery,
    ) -> Result<Vec<ProtoSummary>, IpcClientError> {
        self.call("torrent.list", query).await
    }

    /// Convenience wrapper for `torrent.get`.
    pub async fn torrent_get(&mut self, id: TorrentId) -> Result<ProtoDetails, IpcClientError> {
        self.call("torrent.get", serde_json::json!({ "id": id }))
            .await
    }

    /// Convenience wrapper for `session.stats`.
    pub async fn session_stats(&mut self) -> Result<ProtoStats, IpcClientError> {
        self.call("session.stats", Value::Null).await
    }

    /// Convenience wrapper for `daemon.status`.
    pub async fn daemon_status(&mut self) -> Result<DaemonStatus, IpcClientError> {
        self.call("daemon.status", Value::Null).await
    }

    /// Convenience wrapper for `daemon.shutdown`.
    pub async fn daemon_shutdown(&mut self) -> Result<(), IpcClientError> {
        let _: Value = self.call("daemon.shutdown", Value::Null).await?;
        Ok(())
    }
}

/// Error returned by [`IpcClient`] carrying a structured `bark-proto` error code.
#[derive(Debug, Clone)]
pub struct IpcClientError {
    /// Machine-readable error code.
    pub code: ErrorCode,
    /// Human-readable message.
    pub message: String,
    /// Optional hint.
    pub hint: Option<String>,
}

impl std::fmt::Display for IpcClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for IpcClientError {}

/// Helper to create a structured JSON-RPC error from an `ErrorPayload`.
#[must_use]
pub fn error_payload(code: ErrorCode, message: String, hint: Option<String>) -> ErrorPayload {
    ErrorPayload {
        code,
        message,
        hint,
    }
}
