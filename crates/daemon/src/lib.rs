//! Background daemon, local IPC server, and service lifecycle management for Bark Torrent.

#![forbid(unsafe_code)]

pub mod convert;
pub mod ipc;
pub mod service;

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

use bark_core::{AppPaths, Config, CoreError, DynEngine, Session};

use crate::ipc::IpcServerContext;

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

/// Guard holding an advisory exclusive lock on `bark.pid` (`§8.1`).
pub struct PidLock {
    file: File,
    path: std::path::PathBuf,
}

impl PidLock {
    /// Acquires an exclusive advisory lock on `pid_file` and writes the current PID.
    pub fn acquire(pid_file: &Path) -> Result<Self, CoreError> {
        if let Some(parent) = pid_file.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(pid_file)?;

        file.try_lock().map_err(|_| {
            CoreError::Conflict(format!(
                "another bark daemon already holds {}",
                pid_file.display()
            ))
        })?;

        file.set_len(0)?;
        writeln!(file, "{}", std::process::id())?;
        file.sync_all()?;

        Ok(Self {
            file,
            path: pid_file.to_path_buf(),
        })
    }
}

impl Drop for PidLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Runs the foreground daemon using the default `librqbit` engine until signalled to exit (`§5.5`).
pub async fn run_daemon(paths: AppPaths, config: Config) -> Result<(), CoreError> {
    paths.ensure_dirs()?;
    let _pid_lock = PidLock::acquire(&paths.pid_file)?;
    let session = Session::open(config, paths.clone()).await?;
    run_daemon_with_session(session, paths).await
}

/// Runs the daemon IPC loop around an injected [`DynEngine`] (used in contract tests).
pub async fn run_daemon_with_engine(
    paths: AppPaths,
    config: Config,
    engine: DynEngine,
) -> Result<(), CoreError> {
    paths.ensure_dirs()?;
    let _pid_lock = PidLock::acquire(&paths.pid_file)?;
    let session = Session::open_with_engine(config, paths.clone(), engine).await?;
    run_daemon_with_session(session, paths).await
}

async fn run_daemon_with_session(session: Session, paths: AppPaths) -> Result<(), CoreError> {
    let (rpc_shutdown_tx, mut rpc_shutdown_rx) = mpsc::channel::<()>(4);
    let (ipc_stop_tx, ipc_stop_rx) = oneshot::channel::<()>();

    let ctx = Arc::new(IpcServerContext {
        session: session.clone(),
        socket_path: paths.socket_path.clone(),
        started_at: Instant::now(),
        shutdown_tx: rpc_shutdown_tx,
    });

    let ipc_handle = tokio::spawn(ipc::serve_ipc(ctx, ipc_stop_rx));

    // Spawn config file watcher (500 ms debounce polling, §11.3).
    let cfg_watch_session = session.clone();
    let cfg_path = paths.config_file.clone();
    let watch_handle = tokio::spawn(async move {
        let mut last_mtime: Option<SystemTime> =
            std::fs::metadata(&cfg_path).and_then(|m| m.modified()).ok();
        let mut ticker = tokio::time::interval(Duration::from_millis(500));
        loop {
            ticker.tick().await;
            let current = std::fs::metadata(&cfg_path).and_then(|m| m.modified()).ok();
            if current != last_mtime && current.is_some() {
                last_mtime = current;
                match cfg_watch_session.reload_config_from_disk().await {
                    Ok(_) => info!("reloaded config.toml"),
                    Err(e) => warn!("failed to reload config.toml (keeping previous): {e}"),
                }
            }
        }
    });

    info!(
        socket = %paths.socket_path.display(),
        pid = std::process::id(),
        "bark daemon ready"
    );

    wait_for_shutdown_signal(&mut rpc_shutdown_rx).await;

    info!("shutting down bark daemon");
    watch_handle.abort();
    let _ = ipc_stop_tx.send(());
    let _ = ipc_handle.await;

    let _ = tokio::time::timeout(Duration::from_secs(3), session.shutdown()).await;
    Ok(())
}

async fn wait_for_shutdown_signal(rpc_rx: &mut mpsc::Receiver<()>) {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).ok();
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = async {
                if let Some(ref mut s) = sigterm {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {}
            _ = rpc_rx.recv() => {}
        }
    }

    #[cfg(not(unix))]
    {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = rpc_rx.recv() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::IpcClient;
    use bark_core::FakeEngine;
    use bark_proto::{
        AddOptionsDto, ListQuery as ProtoListQuery, SelectorDto, TorrentAddParams, TorrentSourceDto,
    };

    #[test]
    fn protocol_version_matches_proto() {
        assert_eq!(PROTOCOL_VERSION, bark_proto::PROTOCOL_VERSION);
    }

    #[tokio::test]
    async fn ipc_round_trip_with_fake_engine() {
        let tmp = tempfile::tempdir().unwrap();
        #[cfg(windows)]
        let socket_path =
            std::path::PathBuf::from(format!(r"\\.\pipe\bark-test-{}", std::process::id()));
        #[cfg(not(windows))]
        let socket_path = tmp.path().join("bark.sock");

        let paths = AppPaths {
            config_file: tmp.path().join("config.toml"),
            data_dir: tmp.path().join("data"),
            log_dir: tmp.path().join("logs"),
            cache_dir: tmp.path().join("cache"),
            download_dir: tmp.path().join("downloads"),
            socket_path,
            pid_file: tmp.path().join("bark.pid"),
        };
        let mut cfg = Config::default();
        cfg.general.download_dir = paths.download_dir.to_string_lossy().into_owned();

        let engine = Arc::new(FakeEngine::new());
        let sock = paths.socket_path.clone();

        let daemon_handle = tokio::spawn(run_daemon_with_engine(paths, cfg, engine.clone()));

        // Wait up to 2s for socket to appear.
        let mut client = None;
        for _ in 0..40 {
            if let Ok(c) = IpcClient::connect(&sock, "bark-test").await {
                client = Some(c);
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let mut client = client.expect("daemon socket should accept connections");

        let add_out = client
            .torrent_add(TorrentAddParams {
                source: TorrentSourceDto::Magnet(format!(
                    "magnet:?xt=urn:btih:{}&dn=Debian",
                    "a".repeat(40)
                )),
                options: AddOptionsDto::default(),
            })
            .await
            .unwrap();
        assert!(!add_out.duplicate);
        assert_eq!(add_out.name, "Debian");

        let list = client
            .torrent_list(ProtoListQuery::default())
            .await
            .unwrap();
        assert_eq!(list.len(), 1);

        let _: bark_proto::BulkActionResult = client
            .call(
                "torrent.pause",
                serde_json::json!({ "selector": SelectorDto::One(add_out.id) }),
            )
            .await
            .unwrap();

        let details = client.torrent_get(add_out.id).await.unwrap();
        assert_eq!(details.state, bark_proto::TorrentState::Paused);

        client.daemon_shutdown().await.unwrap();
        tokio::time::timeout(Duration::from_secs(10), daemon_handle)
            .await
            .expect("daemon should exit within 10s of daemon.shutdown")
            .unwrap()
            .unwrap();
        assert!(engine.was_shutdown());
    }
}
