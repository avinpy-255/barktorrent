//! `Session` handle and single-writer `SessionActor` (`§5.4`, `§6.2`, `§7`).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, mpsc, oneshot, watch};
use tracing::{info, warn};

use crate::config::{Config, LoadedConfig};
use crate::engine_librqbit::LibrqbitEngine;
use crate::paths::AppPaths;
use crate::sanitize::check_allowed_root;
use crate::store::{NewStoredTorrent, Store, StoredTorrent};
use crate::units::{parse_duration_secs, parse_rate};
use crate::{
    AddOptions, AddOutcome, CoreError, DynEngine, EngineCapabilities, EngineTorrentId,
    EngineTorrentSnapshot, ErrorCode, Event, FileChange, FilePriority, LimitScope, ListQuery,
    NoticeLevel, ProgressDelta, QueueMove, RateLimits, Selector, SequencedEvent, SessionSnapshot,
    SessionStats, SortDir, SortField, StreamReader, TorrentDetails, TorrentId, TorrentOptionsPatch,
    TorrentSource, TorrentState, TorrentSummary, TrackerEdit, TrackerInfo,
};

const EVENT_CHANNEL_CAPACITY: usize = 1024;
const TICK_INTERVAL: Duration = Duration::from_millis(500);

/// Public handle to the running session actor (`§6.2`).
#[derive(Clone)]
pub struct Session {
    tx: mpsc::Sender<ActorCmd>,
    snapshot_rx: watch::Receiver<Arc<SessionSnapshot>>,
    events_tx: broadcast::Sender<SequencedEvent>,
    config_rx: watch::Receiver<Arc<Config>>,
    engine: DynEngine,
    paths: AppPaths,
}

enum ActorCmd {
    Add {
        src: TorrentSource,
        opts: AddOptions,
        reply: oneshot::Sender<Result<AddOutcome, CoreError>>,
    },
    List {
        query: ListQuery,
        reply: oneshot::Sender<Vec<TorrentSummary>>,
    },
    Get {
        id: TorrentId,
        reply: oneshot::Sender<Result<TorrentDetails, CoreError>>,
    },
    ResolveSelector {
        selector: Selector,
        reply: oneshot::Sender<Result<Vec<TorrentId>, CoreError>>,
    },
    Pause {
        ids: Vec<TorrentId>,
        reply: oneshot::Sender<Result<Vec<TorrentId>, CoreError>>,
    },
    Resume {
        ids: Vec<TorrentId>,
        force: bool,
        reply: oneshot::Sender<Result<Vec<TorrentId>, CoreError>>,
    },
    Remove {
        ids: Vec<TorrentId>,
        delete_files: bool,
        reply: oneshot::Sender<Result<Vec<TorrentId>, CoreError>>,
    },
    Recheck {
        ids: Vec<TorrentId>,
        reply: oneshot::Sender<Result<Vec<TorrentId>, CoreError>>,
    },
    MoveStorage {
        id: TorrentId,
        dest: PathBuf,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    SetFiles {
        id: TorrentId,
        changes: Vec<FileChange>,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    SetTorrentOptions {
        id: TorrentId,
        patch: TorrentOptionsPatch,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    QueueMove {
        id: TorrentId,
        mv: QueueMove,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    TrackersEdit {
        id: TorrentId,
        edit: TrackerEdit,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    SetGlobalLimits {
        limits: RateLimits,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    SetAltSpeed {
        on: bool,
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
    UpdateConfig {
        config: Box<Config>,
        reply: oneshot::Sender<Result<Arc<Config>, CoreError>>,
    },
    StreamReader {
        id: TorrentId,
        file_index: usize,
        reply: oneshot::Sender<Result<Box<dyn StreamReader>, CoreError>>,
    },
    Shutdown {
        reply: oneshot::Sender<Result<(), CoreError>>,
    },
}

struct ManagedEntry {
    stored: StoredTorrent,
    engine_id: EngineTorrentId,
    engine_snap: EngineTorrentSnapshot,
    queued: bool,
    goal_completed: bool,
    force_active: bool,
    seeding_started_at: Option<Instant>,
}

struct ActorState {
    config: Config,
    config_version: u64,
    store: Store,
    engine: DynEngine,
    entries: HashMap<TorrentId, ManagedEntry>,
    hash_index: HashMap<String, TorrentId>,
    alt_speed_on: bool,
    manual_limits: RateLimits,
    seq: u64,
    started_at: Instant,
    snapshot_tx: watch::Sender<Arc<SessionSnapshot>>,
    events_tx: broadcast::Sender<SequencedEvent>,
    config_tx: watch::Sender<Arc<Config>>,
}

impl Session {
    /// Opens a session backed by the default `librqbit` engine (`§6.2`).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if directories, SQLite store, or engine initialization fails.
    pub async fn open(cfg: Config, paths: AppPaths) -> Result<Self, CoreError> {
        paths.ensure_dirs()?;
        let engine = Arc::new(LibrqbitEngine::open(&cfg, &paths).await?);
        Self::open_with_engine(cfg, paths, engine).await
    }

    /// Opens a session using a caller-supplied [`crate::Engine`] (for example `FakeEngine` in tests).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError`] if the database or reconciliation fails.
    pub async fn open_with_engine(
        cfg: Config,
        paths: AppPaths,
        engine: DynEngine,
    ) -> Result<Self, CoreError> {
        paths.ensure_dirs()?;
        let db_path = paths.db_path();
        let pre_check = db_path.exists();
        let (store, integrity_warning) = Store::open(&db_path, pre_check)?;

        if store.was_unclean_shutdown()? {
            warn!("previous daemon shutdown was unclean; verified database integrity");
        }
        store.set_shutdown_state(false)?;

        let manual_limits = RateLimits {
            download_bps: parse_rate(&cfg.limits.download)?,
            upload_bps: parse_rate(&cfg.limits.upload)?,
        };

        let (events_tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        let initial_snapshot = Arc::new(SessionSnapshot {
            seq: 0,
            torrents: Vec::new(),
            stats: SessionStats::default(),
            config_version: 1,
        });
        let (snapshot_tx, snapshot_rx) = watch::channel(initial_snapshot);
        let (config_tx, config_rx) = watch::channel(Arc::new(cfg.clone()));

        let mut actor = ActorState {
            config: cfg,
            config_version: 1,
            store,
            engine: engine.clone(),
            entries: HashMap::new(),
            hash_index: HashMap::new(),
            alt_speed_on: false,
            manual_limits,
            seq: 0,
            started_at: Instant::now(),
            snapshot_tx,
            events_tx: events_tx.clone(),
            config_tx,
        };

        if let Some(msg) = integrity_warning {
            warn!("{msg}");
            actor.emit(Event::Notice {
                level: NoticeLevel::Warning,
                message: msg,
            });
        }

        actor.reconcile_startup().await?;
        actor.enforce_queue().await;
        actor.publish_snapshot().await;

        let (tx, rx) = mpsc::channel(256);
        tokio::spawn(actor.run(rx));

        Ok(Self {
            tx,
            snapshot_rx,
            events_tx,
            config_rx,
            engine,
            paths,
        })
    }

    /// Returns active engine capabilities.
    #[must_use]
    pub fn capabilities(&self) -> EngineCapabilities {
        self.engine.capabilities()
    }

    /// Returns the active listening port if bound.
    #[must_use]
    pub fn listen_port(&self) -> Option<u16> {
        self.engine.listen_port()
    }

    /// Returns the resolved [`AppPaths`] for this session.
    #[must_use]
    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    /// Returns the latest cached [`SessionSnapshot`] (`§5.4`).
    #[must_use]
    pub fn snapshot(&self) -> Arc<SessionSnapshot> {
        self.snapshot_rx.borrow().clone()
    }

    /// Returns the current [`SessionStats`].
    #[must_use]
    pub fn stats(&self) -> SessionStats {
        self.snapshot_rx.borrow().stats.clone()
    }

    /// Returns the current active [`Config`].
    #[must_use]
    pub fn config(&self) -> Arc<Config> {
        self.config_rx.borrow().clone()
    }

    /// Subscribes to real-time [`SequencedEvent`]s (`§7`).
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<SequencedEvent> {
        self.events_tx.subscribe()
    }

    /// Adds a torrent from magnet, file, bytes, or URL (`FR-ADD-01..06`).
    pub async fn add(&self, src: TorrentSource, opts: AddOptions) -> Result<AddOutcome, CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::Add { src, opts, reply }).await?;
        rx.await.map_err(actor_closed)?
    }

    /// Lists torrents matching `query` (`FR-ORG-03`, `FR-ORG-04`).
    pub async fn list(&self, query: &ListQuery) -> Result<Vec<TorrentSummary>, CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::List {
            query: query.clone(),
            reply,
        })
        .await?;
        rx.await.map_err(actor_closed)
    }

    /// Returns full details for one torrent (`FR-FILE-01`, `§6.3`).
    pub async fn get(&self, id: TorrentId) -> Result<TorrentDetails, CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::Get { id, reply }).await?;
        rx.await.map_err(actor_closed)?
    }

    /// Resolves a [`Selector`] into concrete [`TorrentId`]s (`§12.3`).
    pub async fn resolve_selector(&self, selector: Selector) -> Result<Vec<TorrentId>, CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::ResolveSelector { selector, reply })
            .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Pauses selected torrents (`FR-LIFE-01`).
    pub async fn pause(&self, selector: Selector) -> Result<Vec<TorrentId>, CoreError> {
        let ids = self.resolve_selector(selector).await?;
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::Pause { ids, reply }).await?;
        rx.await.map_err(actor_closed)?
    }

    /// Resumes selected torrents (`FR-LIFE-01`), optionally bypassing queue limits (`force`).
    pub async fn resume(
        &self,
        selector: Selector,
        force: bool,
    ) -> Result<Vec<TorrentId>, CoreError> {
        let ids = self.resolve_selector(selector).await?;
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::Resume { ids, force, reply })
            .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Removes selected torrents, optionally deleting data (`FR-LIFE-02`).
    pub async fn remove(
        &self,
        selector: Selector,
        delete_files: bool,
    ) -> Result<Vec<TorrentId>, CoreError> {
        let ids = self.resolve_selector(selector).await?;
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::Remove {
            ids,
            delete_files,
            reply,
        })
        .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Forces piece recheck on selected torrents (`FR-LIFE-04`).
    pub async fn recheck(&self, selector: Selector) -> Result<Vec<TorrentId>, CoreError> {
        let ids = self.resolve_selector(selector).await?;
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::Recheck { ids, reply }).await?;
        rx.await.map_err(actor_closed)?
    }

    /// Moves a torrent's data directory (`FR-LIFE-05`, `SEC-05`).
    pub async fn move_storage(&self, id: TorrentId, dest: PathBuf) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::MoveStorage { id, dest, reply })
            .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Updates file selection/priorities for a torrent (`FR-FILE-02`, `FR-FILE-03`).
    pub async fn set_files(
        &self,
        id: TorrentId,
        changes: Vec<FileChange>,
    ) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::SetFiles { id, changes, reply })
            .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Updates per-torrent options, labels, name, sequential flag, or limits.
    pub async fn set_torrent_options(
        &self,
        id: TorrentId,
        patch: TorrentOptionsPatch,
    ) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::SetTorrentOptions { id, patch, reply })
            .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Moves a torrent in the queue (`FR-LIFE-06`).
    pub async fn queue_move(&self, id: TorrentId, mv: QueueMove) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::QueueMove { id, mv, reply }).await?;
        rx.await.map_err(actor_closed)?
    }

    /// Edits trackers for a torrent (`FR-LIFE-10`).
    pub async fn trackers_edit(&self, id: TorrentId, edit: TrackerEdit) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::TrackersEdit { id, edit, reply })
            .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Sets global bandwidth rate limits (`FR-LIM-01`).
    pub async fn set_global_limits(&self, limits: RateLimits) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::SetGlobalLimits { limits, reply })
            .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Toggles alternative speed limits (`FR-LIM-04`).
    pub async fn set_alt_speed(&self, on: bool) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::SetAltSpeed { on, reply }).await?;
        rx.await.map_err(actor_closed)?
    }

    /// Applies a reloaded configuration live (`§11.3`).
    pub async fn update_config(&self, config: Config) -> Result<Arc<Config>, CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::UpdateConfig {
            config: Box::new(config),
            reply,
        })
        .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Reloads `config.toml` from disk and applies it live.
    pub async fn reload_config_from_disk(&self) -> Result<LoadedConfig, CoreError> {
        let loaded = Config::load(&self.paths.config_file)?;
        for w in &loaded.warnings {
            warn!("{w}");
        }
        self.update_config(loaded.config.clone()).await?;
        Ok(loaded)
    }

    /// Opens a seekable stream reader for a file inside a torrent.
    pub async fn stream_reader(
        &self,
        id: TorrentId,
        file_index: usize,
    ) -> Result<Box<dyn StreamReader>, CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::StreamReader {
            id,
            file_index,
            reply,
        })
        .await?;
        rx.await.map_err(actor_closed)?
    }

    /// Gracefully shuts down the session (`§5.5`).
    pub async fn shutdown(&self) -> Result<(), CoreError> {
        let (reply, rx) = oneshot::channel();
        self.send_cmd(ActorCmd::Shutdown { reply }).await?;
        rx.await.map_err(actor_closed)?
    }

    async fn send_cmd(&self, cmd: ActorCmd) -> Result<(), CoreError> {
        self.tx
            .send(cmd)
            .await
            .map_err(|_| CoreError::Internal("session actor has stopped".to_owned()))
    }
}

impl ActorState {
    async fn run(mut self, mut rx: mpsc::Receiver<ActorCmd>) {
        let mut tick = tokio::time::interval(TICK_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

        loop {
            tokio::select! {
                _ = tick.tick() => {
                    self.on_tick().await;
                }
                maybe_cmd = rx.recv() => {
                    let Some(cmd) = maybe_cmd else {
                        break;
                    };
                    if self.handle_cmd(cmd).await {
                        break;
                    }
                }
            }
        }
    }

    async fn handle_cmd(&mut self, cmd: ActorCmd) -> bool {
        match cmd {
            ActorCmd::Add { src, opts, reply } => {
                let res = self.cmd_add(src, opts).await;
                let _ = reply.send(res);
            }
            ActorCmd::List { query, reply } => {
                let res = self.build_list(&query);
                let _ = reply.send(res);
            }
            ActorCmd::Get { id, reply } => {
                let res = self.cmd_get(id).await;
                let _ = reply.send(res);
            }
            ActorCmd::ResolveSelector { selector, reply } => {
                let res = self.resolve_selector(&selector);
                let _ = reply.send(res);
            }
            ActorCmd::Pause { ids, reply } => {
                let res = self.cmd_pause(&ids).await;
                let _ = reply.send(res);
            }
            ActorCmd::Resume { ids, force, reply } => {
                let res = self.cmd_resume(&ids, force).await;
                let _ = reply.send(res);
            }
            ActorCmd::Remove {
                ids,
                delete_files,
                reply,
            } => {
                let res = self.cmd_remove(&ids, delete_files).await;
                let _ = reply.send(res);
            }
            ActorCmd::Recheck { ids, reply } => {
                let res = self.cmd_recheck(&ids).await;
                let _ = reply.send(res);
            }
            ActorCmd::MoveStorage { id, dest, reply } => {
                let res = self.cmd_move_storage(id, dest).await;
                let _ = reply.send(res);
            }
            ActorCmd::SetFiles { id, changes, reply } => {
                let res = self.cmd_set_files(id, changes).await;
                let _ = reply.send(res);
            }
            ActorCmd::SetTorrentOptions { id, patch, reply } => {
                let res = self.cmd_set_options(id, patch).await;
                let _ = reply.send(res);
            }
            ActorCmd::QueueMove { id, mv, reply } => {
                let res = self.cmd_queue_move(id, mv).await;
                let _ = reply.send(res);
            }
            ActorCmd::TrackersEdit { id, edit, reply } => {
                let res = self.cmd_trackers_edit(id, edit).await;
                let _ = reply.send(res);
            }
            ActorCmd::SetGlobalLimits { limits, reply } => {
                let res = self.cmd_set_global_limits(limits).await;
                let _ = reply.send(res);
            }
            ActorCmd::SetAltSpeed { on, reply } => {
                let res = self.cmd_set_alt_speed(on).await;
                let _ = reply.send(res);
            }
            ActorCmd::UpdateConfig { config, reply } => {
                let res = self.cmd_update_config(*config).await;
                let _ = reply.send(res);
            }
            ActorCmd::StreamReader {
                id,
                file_index,
                reply,
            } => {
                let res = match self.entries.get(&id) {
                    Some(e) => self.engine.stream_reader(&e.engine_id, file_index).await,
                    None => Err(CoreError::NotFound(format!("torrent {id}"))),
                };
                let _ = reply.send(res);
            }
            ActorCmd::Shutdown { reply } => {
                let res = self.cmd_shutdown().await;
                let _ = reply.send(res);
                return true;
            }
        }
        false
    }

    async fn reconcile_startup(&mut self) -> Result<(), CoreError> {
        let engine_list = self.engine.list_torrents().await;
        let mut by_hash: HashMap<String, EngineTorrentSnapshot> = engine_list
            .into_iter()
            .map(|s| (s.info_hash.to_ascii_lowercase(), s))
            .collect();

        let db_rows = self.store.list_torrents()?;
        for row in db_rows {
            let hash_key = row.info_hash.to_ascii_lowercase();
            if let Some(snap) = by_hash.remove(&hash_key) {
                let id = row.id;
                let engine_id = snap.engine_id.clone();
                if row.user_paused && snap.state != TorrentState::Paused {
                    let _ = self.engine.pause(&engine_id).await;
                }
                self.hash_index.insert(hash_key, id);
                self.entries.insert(
                    id,
                    ManagedEntry {
                        stored: row,
                        engine_id,
                        engine_snap: snap,
                        queued: false,
                        goal_completed: false,
                        force_active: false,
                        seeding_started_at: None,
                    },
                );
            } else {
                warn!(
                    id = row.id,
                    info_hash = %row.info_hash,
                    "dropping DB torrent missing from engine resume store"
                );
                self.store.delete_torrent(row.id)?;
            }
        }

        // Adopt orphaned engine torrents not present in DB (§10.2).
        let now = now_unix();
        for (hash, snap) in by_hash {
            let stored = self.store.insert_torrent(&NewStoredTorrent {
                info_hash: hash.clone(),
                name_override: None,
                save_path: snap.save_path.clone(),
                category: None,
                user_paused: snap.state == TorrentState::Paused,
                sequential: false,
                limit_down: None,
                limit_up: None,
                max_peers: None,
                ratio_goal: None,
                seed_time_goal: None,
                source: "adopted".to_owned(),
                added_at: now,
                labels: Vec::new(),
            })?;
            let id = stored.id;
            info!(id, info_hash = %hash, "adopted orphan engine torrent");
            self.hash_index.insert(hash, id);
            self.entries.insert(
                id,
                ManagedEntry {
                    stored,
                    engine_id: snap.engine_id.clone(),
                    engine_snap: snap,
                    queued: false,
                    goal_completed: false,
                    force_active: false,
                    seeding_started_at: None,
                },
            );
        }

        Ok(())
    }

    async fn cmd_add(
        &mut self,
        src: TorrentSource,
        opts: AddOptions,
    ) -> Result<AddOutcome, CoreError> {
        let save_path = match &opts.save_path {
            Some(custom) => {
                let allowed = self.config.resolved_allowed_roots();
                check_allowed_root(custom, &allowed)?;
                std::fs::create_dir_all(custom)?;
                custom.clone()
            }
            None => {
                let dl = self.config.resolved_download_dir();
                std::fs::create_dir_all(&dl)?;
                dl
            }
        };

        let source_tag = opts.source_tag.clone().unwrap_or_else(|| {
            match &src {
                TorrentSource::Magnet(_) => "magnet",
                TorrentSource::File(_) | TorrentSource::Bytes(_) => "file",
                TorrentSource::Url(_) => "url",
            }
            .to_owned()
        });

        let paused = opts.paused || self.config.general.start_paused;
        let limits = opts.limits.unwrap_or_default();

        let add_res = self
            .engine
            .add(crate::EngineAddRequest {
                source: src,
                save_path: save_path.clone(),
                paused,
                selected_files: opts.selected_files.clone(),
                limits,
                skip_check: opts.skip_check,
            })
            .await?;

        let hash_key = add_res.info_hash.to_ascii_lowercase();
        if let Some(&existing_id) = self.hash_index.get(&hash_key) {
            if opts.fail_on_duplicate {
                return Err(CoreError::Duplicate(format!(
                    "torrent {existing_id} ({hash_key}) already exists"
                )));
            }
            let existing = self
                .entries
                .get(&existing_id)
                .ok_or_else(|| CoreError::Internal("hash_index out of sync".to_owned()))?;
            return Ok(AddOutcome {
                id: existing_id,
                info_hash: hash_key,
                name: existing.display_name(),
                duplicate: true,
            });
        }

        let stored = self.store.insert_torrent(&NewStoredTorrent {
            info_hash: hash_key.clone(),
            name_override: None,
            save_path: add_res.save_path.clone(),
            category: opts.category.clone(),
            user_paused: paused,
            sequential: opts.sequential,
            limit_down: limits.download_bps,
            limit_up: limits.upload_bps,
            max_peers: None,
            ratio_goal: None,
            seed_time_goal: None,
            source: source_tag,
            added_at: now_unix(),
            labels: opts.labels.clone(),
        })?;

        let id = stored.id;
        let snap = self
            .engine
            .snapshot(&add_res.engine_id)
            .await
            .unwrap_or_else(|| EngineTorrentSnapshot {
                engine_id: add_res.engine_id.clone(),
                info_hash: hash_key.clone(),
                name: add_res.name.clone(),
                state: if paused {
                    TorrentState::Paused
                } else {
                    TorrentState::Downloading
                },
                progress: 0.0,
                total_bytes: 0,
                downloaded_bytes: 0,
                uploaded_bytes: 0,
                down_rate: 0,
                up_rate: 0,
                eta_secs: None,
                peers: 0,
                seeds: 0,
                piece_size: 0,
                piece_count: 0,
                private: false,
                save_path: add_res.save_path.clone(),
                comment: None,
                created_by: None,
                files: Vec::new(),
                error: None,
                error_code: None,
            });

        let entry = ManagedEntry {
            stored,
            engine_id: add_res.engine_id,
            engine_snap: snap,
            queued: false,
            goal_completed: false,
            force_active: false,
            seeding_started_at: None,
        };
        let summary = entry.summary();
        let name = summary.name.clone();
        self.hash_index.insert(hash_key.clone(), id);
        self.entries.insert(id, entry);

        self.enforce_queue().await;
        self.emit(Event::TorrentAdded(self.entries[&id].summary()));
        self.publish_snapshot().await;

        Ok(AddOutcome {
            id,
            info_hash: hash_key,
            name,
            duplicate: false,
        })
    }

    async fn cmd_get(&mut self, id: TorrentId) -> Result<TorrentDetails, CoreError> {
        let entry = self
            .entries
            .get(&id)
            .ok_or_else(|| CoreError::NotFound(format!("torrent {id}")))?;
        let eid = entry.engine_id.clone();
        let fresh_snap = self.engine.snapshot(&eid).await;
        let peers = self.engine.peers(&eid).await;
        let mut trackers = self.engine.trackers(&eid).await;
        let (added_trackers, removed_trackers) = self.store.list_tracker_overrides(id)?;
        if !removed_trackers.is_empty() {
            let rm_set: HashSet<&str> = removed_trackers.iter().map(String::as_str).collect();
            trackers.retain(|t| !rm_set.contains(t.url.as_str()));
        }
        for url in added_trackers {
            if !trackers.iter().any(|t| t.url == url) {
                trackers.push(TrackerInfo {
                    url,
                    tier: 0,
                    status: "configured".to_owned(),
                    seeders: None,
                    leechers: None,
                    last_announce: None,
                    next_announce: None,
                    message: Some(
                        "saved in bark.db (takes effect on next session open)".to_owned(),
                    ),
                });
            }
        }

        let entry = self.entries.get_mut(&id).unwrap();
        if let Some(s) = fresh_snap {
            entry.engine_snap = s;
        }
        let summary = entry.summary();
        let magnet = format!(
            "magnet:?xt=urn:btih:{}&dn={}",
            summary.info_hash,
            url_encode_component(&summary.name)
        );
        Ok(TorrentDetails {
            summary,
            save_path: entry.stored.save_path.clone(),
            piece_size: entry.engine_snap.piece_size,
            piece_count: entry.engine_snap.piece_count,
            private: entry.engine_snap.private,
            magnet,
            comment: entry.engine_snap.comment.clone(),
            created_by: entry.engine_snap.created_by.clone(),
            files: entry.engine_snap.files.clone(),
            peers,
            trackers,
        })
    }

    async fn cmd_pause(&mut self, ids: &[TorrentId]) -> Result<Vec<TorrentId>, CoreError> {
        let mut paused = Vec::new();
        for &id in ids {
            let Some(entry) = self.entries.get_mut(&id) else {
                continue;
            };
            let old_state = entry.effective_state();
            entry.stored.user_paused = true;
            entry.queued = false;
            entry.force_active = false;
            self.store.set_user_paused(id, true)?;
            self.engine.pause(&entry.engine_id).await?;
            if let Some(s) = self.engine.snapshot(&entry.engine_id).await {
                entry.engine_snap = s;
            }
            let new_state = entry.effective_state();
            if old_state != new_state {
                self.emit(Event::TorrentStateChanged {
                    id,
                    old: old_state,
                    new: new_state,
                });
            }
            paused.push(id);
        }
        self.enforce_queue().await;
        self.publish_snapshot().await;
        Ok(paused)
    }

    async fn cmd_resume(
        &mut self,
        ids: &[TorrentId],
        force: bool,
    ) -> Result<Vec<TorrentId>, CoreError> {
        let mut resumed = Vec::new();
        for &id in ids {
            let Some(entry) = self.entries.get_mut(&id) else {
                continue;
            };
            entry.stored.user_paused = false;
            entry.goal_completed = false;
            entry.force_active = force;
            self.store.set_user_paused(id, false)?;
            resumed.push(id);
        }
        self.enforce_queue().await;
        self.publish_snapshot().await;
        Ok(resumed)
    }

    async fn cmd_remove(
        &mut self,
        ids: &[TorrentId],
        delete_files: bool,
    ) -> Result<Vec<TorrentId>, CoreError> {
        let mut removed = Vec::new();
        for &id in ids {
            let Some(entry) = self.entries.remove(&id) else {
                continue;
            };
            self.hash_index
                .remove(&entry.stored.info_hash.to_ascii_lowercase());
            self.engine.remove(&entry.engine_id, delete_files).await?;
            self.store.delete_torrent(id)?;
            self.emit(Event::TorrentRemoved { id });
            removed.push(id);
        }
        self.enforce_queue().await;
        self.publish_snapshot().await;
        Ok(removed)
    }

    async fn cmd_recheck(&mut self, ids: &[TorrentId]) -> Result<Vec<TorrentId>, CoreError> {
        let mut checked = Vec::new();
        for &id in ids {
            let entry = self
                .entries
                .get(&id)
                .ok_or_else(|| CoreError::NotFound(format!("torrent {id}")))?;
            self.engine.recheck(&entry.engine_id).await?;
            checked.push(id);
        }
        self.publish_snapshot().await;
        Ok(checked)
    }

    async fn cmd_move_storage(&mut self, id: TorrentId, dest: PathBuf) -> Result<(), CoreError> {
        let allowed = self.config.resolved_allowed_roots();
        let clean_dest = check_allowed_root(&dest, &allowed)?;

        let entry = self
            .entries
            .get(&id)
            .ok_or_else(|| CoreError::NotFound(format!("torrent {id}")))?;
        if entry.effective_state() == TorrentState::Checking {
            return Err(CoreError::Conflict(
                "cannot move storage while torrent is checking".to_owned(),
            ));
        }

        let old_root = entry.stored.save_path.clone();
        if old_root == clean_dest {
            return Ok(());
        }

        let was_paused = entry.stored.user_paused;
        let eid = entry.engine_id.clone();
        let files: Vec<PathBuf> = entry
            .engine_snap
            .files
            .iter()
            .map(|f| PathBuf::from(&f.path))
            .collect();
        let torrent_name = entry.engine_snap.name.clone();

        if !was_paused {
            self.engine.pause(&eid).await?;
        }

        let dest_clone = clean_dest.clone();
        tokio::task::spawn_blocking(move || -> Result<(), CoreError> {
            std::fs::create_dir_all(&dest_clone)?;
            let src_sub = old_root.join(&torrent_name);
            let use_sub = files.len() > 1 && src_sub.exists();
            let base_src = if use_sub { &src_sub } else { &old_root };
            let base_dst = if use_sub {
                dest_clone.join(&torrent_name)
            } else {
                dest_clone.clone()
            };

            for rel in files {
                let s = base_src.join(&rel);
                if s.exists() {
                    let d = base_dst.join(&rel);
                    if let Some(p) = d.parent() {
                        std::fs::create_dir_all(p)?;
                    }
                    if std::fs::rename(&s, &d).is_err() {
                        std::fs::copy(&s, &d)?;
                        std::fs::remove_file(&s)?;
                    }
                }
            }
            Ok(())
        })
        .await
        .map_err(|e| CoreError::Internal(format!("move task failed: {e}")))??;

        self.store.set_save_path(id, &clean_dest)?;
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.stored.save_path = clean_dest;
        }
        if !was_paused {
            let _ = self.engine.resume(&eid).await;
        }
        self.publish_snapshot().await;
        Ok(())
    }

    async fn cmd_set_files(
        &mut self,
        id: TorrentId,
        changes: Vec<FileChange>,
    ) -> Result<(), CoreError> {
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| CoreError::NotFound(format!("torrent {id}")))?;
        let total_files = entry.engine_snap.files.len();
        for ch in &changes {
            if ch.index >= total_files {
                return Err(CoreError::InvalidInput(format!(
                    "file index {} out of range (0..{total_files})",
                    ch.index
                )));
            }
            entry.engine_snap.files[ch.index].priority = ch.priority;
        }

        let selected: Vec<usize> = entry
            .engine_snap
            .files
            .iter()
            .filter(|f| f.priority != FilePriority::Skip)
            .map(|f| f.index)
            .collect();
        let eid = entry.engine_id.clone();
        self.engine.set_selected_files(&eid, &selected).await?;
        self.publish_snapshot().await;
        Ok(())
    }

    async fn cmd_set_options(
        &mut self,
        id: TorrentId,
        patch: TorrentOptionsPatch,
    ) -> Result<(), CoreError> {
        let entry = self
            .entries
            .get_mut(&id)
            .ok_or_else(|| CoreError::NotFound(format!("torrent {id}")))?;

        if let Some(name) = &patch.name {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err(CoreError::InvalidInput(
                    "torrent display name cannot be empty".to_owned(),
                ));
            }
            self.store.set_name_override(id, Some(trimmed))?;
            entry.stored.name_override = Some(trimmed.to_owned());
        }
        if let Some(seq) = patch.sequential {
            self.store.set_sequential(id, seq)?;
            entry.stored.sequential = seq;
        }
        if let Some(limits) = patch.limits {
            self.store
                .set_limits(id, limits.download_bps, limits.upload_bps)?;
            entry.stored.limit_down = limits.download_bps;
            entry.stored.limit_up = limits.upload_bps;
            if self.engine.capabilities().per_torrent_limits {
                self.engine
                    .set_limits(LimitScope::Torrent(entry.engine_id.clone()), limits)
                    .await?;
            }
        }
        for label in &patch.add_labels {
            self.store.add_label(id, label)?;
            let trimmed = label.trim().to_owned();
            if !trimmed.is_empty() && !entry.stored.labels.contains(&trimmed) {
                entry.stored.labels.push(trimmed);
                entry.stored.labels.sort();
            }
        }
        for label in &patch.remove_labels {
            self.store.remove_label(id, label)?;
            let trimmed = label.trim();
            entry.stored.labels.retain(|l| l != trimmed);
        }

        self.publish_snapshot().await;
        Ok(())
    }

    async fn cmd_queue_move(&mut self, id: TorrentId, mv: QueueMove) -> Result<(), CoreError> {
        if !self.entries.contains_key(&id) {
            return Err(CoreError::NotFound(format!("torrent {id}")));
        }

        let mut ordered: Vec<(u32, TorrentId)> = self
            .entries
            .values()
            .map(|e| (e.stored.queue_pos, e.stored.id))
            .collect();
        ordered.sort();
        let mut ids: Vec<TorrentId> = ordered.into_iter().map(|(_, tid)| tid).collect();

        let pos = ids
            .iter()
            .position(|&x| x == id)
            .ok_or_else(|| CoreError::NotFound(format!("torrent {id}")))?;

        match mv {
            QueueMove::Up if pos > 0 => ids.swap(pos, pos - 1),
            QueueMove::Down if pos + 1 < ids.len() => ids.swap(pos, pos + 1),
            QueueMove::Top => {
                let item = ids.remove(pos);
                ids.insert(0, item);
            }
            QueueMove::Bottom => {
                let item = ids.remove(pos);
                ids.push(item);
            }
            QueueMove::Up | QueueMove::Down => {}
        }

        self.store.update_queue_positions(&ids)?;
        for (idx, tid) in ids.iter().enumerate() {
            if let Some(e) = self.entries.get_mut(tid) {
                e.stored.queue_pos = (idx + 1) as u32;
            }
        }

        self.enforce_queue().await;
        self.publish_snapshot().await;
        Ok(())
    }

    async fn cmd_trackers_edit(
        &mut self,
        id: TorrentId,
        edit: TrackerEdit,
    ) -> Result<(), CoreError> {
        let entry = self
            .entries
            .get(&id)
            .ok_or_else(|| CoreError::NotFound(format!("torrent {id}")))?;

        if entry.engine_snap.private {
            return Err(CoreError::Conflict(
                "cannot edit trackers on a private torrent (BEP 27)".to_owned(),
            ));
        }

        match &edit {
            TrackerEdit::Add(urls) | TrackerEdit::Replace(urls) => {
                for raw in urls {
                    validate_tracker_url(raw)?;
                }
            }
            TrackerEdit::Remove(urls) => {
                if urls.iter().all(|u| u.trim().is_empty()) {
                    return Err(CoreError::InvalidInput(
                        "tracker URL cannot be empty".to_owned(),
                    ));
                }
            }
        }

        match edit {
            TrackerEdit::Add(urls) => self.store.edit_trackers(id, &urls, &[])?,
            TrackerEdit::Remove(urls) => self.store.edit_trackers(id, &[], &urls)?,
            TrackerEdit::Replace(urls) => {
                let engine_urls: Vec<String> = self
                    .engine
                    .trackers(&entry.engine_id)
                    .await
                    .into_iter()
                    .map(|t| t.url)
                    .collect();
                let (prev_added, _) = self.store.list_tracker_overrides(id)?;
                let mut to_remove = engine_urls;
                for prev in prev_added {
                    if !urls.iter().any(|u| u.trim() == prev) {
                        to_remove.push(prev);
                    }
                }
                self.store.edit_trackers(id, &urls, &to_remove)?;
            }
        }
        self.publish_snapshot().await;
        Ok(())
    }

    async fn cmd_set_global_limits(&mut self, limits: RateLimits) -> Result<(), CoreError> {
        self.manual_limits = limits;
        if !self.alt_speed_on {
            self.engine.set_limits(LimitScope::Global, limits).await?;
            self.emit(Event::LimitsChanged(limits));
        }
        self.publish_snapshot().await;
        Ok(())
    }

    async fn cmd_set_alt_speed(&mut self, on: bool) -> Result<(), CoreError> {
        self.alt_speed_on = on;
        let effective = if on {
            RateLimits {
                download_bps: parse_rate(&self.config.limits.alt_download)?,
                upload_bps: parse_rate(&self.config.limits.alt_upload)?,
            }
        } else {
            self.manual_limits
        };
        self.engine
            .set_limits(LimitScope::Global, effective)
            .await?;
        self.emit(Event::AltSpeedChanged(on));
        self.emit(Event::LimitsChanged(effective));
        self.publish_snapshot().await;
        Ok(())
    }

    async fn cmd_update_config(&mut self, config: Config) -> Result<Arc<Config>, CoreError> {
        let dl = parse_rate(&config.limits.download)?;
        let ul = parse_rate(&config.limits.upload)?;
        self.manual_limits = RateLimits {
            download_bps: dl,
            upload_bps: ul,
        };
        self.config = config.clone();
        self.config_version += 1;
        let arc_cfg = Arc::new(config);
        let _ = self.config_tx.send(arc_cfg.clone());

        let effective = if self.alt_speed_on {
            RateLimits {
                download_bps: parse_rate(&self.config.limits.alt_download)?,
                upload_bps: parse_rate(&self.config.limits.alt_upload)?,
            }
        } else {
            self.manual_limits
        };
        self.engine
            .set_limits(LimitScope::Global, effective)
            .await?;
        self.enforce_queue().await;
        self.publish_snapshot().await;
        Ok(arc_cfg)
    }

    async fn cmd_shutdown(&mut self) -> Result<(), CoreError> {
        self.emit(Event::DaemonShuttingDown);
        for entry in self.entries.values() {
            let _ = self.store.update_totals(
                entry.stored.id,
                entry.engine_snap.downloaded_bytes,
                entry.engine_snap.uploaded_bytes,
                entry.stored.completed_at,
            );
        }
        let _ = self.engine.shutdown().await;
        self.store.set_shutdown_state(true)?;
        Ok(())
    }

    async fn on_tick(&mut self) {
        let live_snaps = self.engine.list_torrents().await;
        let by_eid: HashMap<EngineTorrentId, EngineTorrentSnapshot> = live_snaps
            .into_iter()
            .map(|s| (s.engine_id.clone(), s))
            .collect();

        let mut deltas = Vec::new();
        let mut changed = false;
        let mut pending_events = Vec::new();
        let mut completed_ids = Vec::new();

        for entry in self.entries.values_mut() {
            let Some(new_snap) = by_eid.get(&entry.engine_id).cloned() else {
                continue;
            };
            let old_state = entry.effective_state();
            let old_progress = entry.engine_snap.progress;
            let old_down = entry.engine_snap.down_rate;
            let old_up = entry.engine_snap.up_rate;
            let old_peers = entry.engine_snap.peers;

            let became_complete = old_progress < 1.0
                && new_snap.progress >= 1.0
                && new_snap.state == TorrentState::Seeding;
            if new_snap.state == TorrentState::Seeding && entry.seeding_started_at.is_none() {
                entry.seeding_started_at = Some(Instant::now());
            }

            entry.engine_snap = new_snap;
            let new_state = entry.effective_state();

            if old_state != new_state {
                changed = true;
                pending_events.push(Event::TorrentStateChanged {
                    id: entry.stored.id,
                    old: old_state,
                    new: new_state,
                });
                if new_state == TorrentState::Error {
                    pending_events.push(Event::TorrentError {
                        id: entry.stored.id,
                        kind: entry.engine_snap.error_code.unwrap_or(ErrorCode::Io),
                        message: entry
                            .engine_snap
                            .error
                            .clone()
                            .unwrap_or_else(|| "unknown torrent error".to_owned()),
                    });
                }
            }

            if became_complete {
                completed_ids.push(entry.stored.id);
                if entry.stored.completed_at.is_none() {
                    let ts = now_unix();
                    entry.stored.completed_at = Some(ts);
                    let _ = self.store.update_totals(
                        entry.stored.id,
                        entry.engine_snap.downloaded_bytes,
                        entry.engine_snap.uploaded_bytes,
                        Some(ts),
                    );
                }
            }

            if (entry.engine_snap.progress - old_progress).abs() > f32::EPSILON
                || entry.engine_snap.down_rate != old_down
                || entry.engine_snap.up_rate != old_up
                || entry.engine_snap.peers != old_peers
            {
                changed = true;
                let summary = entry.summary();
                deltas.push(ProgressDelta {
                    id: summary.id,
                    progress: summary.progress,
                    down_rate: summary.down_rate,
                    up_rate: summary.up_rate,
                    eta_secs: summary.eta_secs,
                    peers: summary.peers.min(u32::from(u16::MAX)) as u16,
                    seeds: summary.seeds.min(u32::from(u16::MAX)) as u16,
                    ratio: summary.ratio,
                });
            }
        }

        for ev in pending_events {
            self.emit(ev);
        }
        for id in completed_ids {
            self.emit(Event::TorrentCompleted { id });
        }

        self.check_seeding_goals().await;
        self.enforce_queue().await;

        if !deltas.is_empty() {
            self.emit(Event::TorrentProgress(deltas));
        }

        let stats = self.compute_stats().await;
        if changed || stats != self.snapshot_tx.borrow().stats {
            self.emit(Event::SessionStats(stats.clone()));
        }
        self.publish_snapshot_with_stats(stats);
    }

    async fn check_seeding_goals(&mut self) {
        let global_ratio = self.config.seeding.ratio_goal;
        let global_time_secs =
            parse_duration_secs(&self.config.seeding.seed_time_goal).unwrap_or(0);
        let action = self.config.seeding.goal_action.clone();

        let mut reached = Vec::new();
        for entry in self.entries.values() {
            if entry.effective_state() != TorrentState::Seeding || entry.goal_completed {
                continue;
            }
            let ratio_goal = entry.stored.ratio_goal.unwrap_or(global_ratio);
            let time_goal = entry.stored.seed_time_goal.unwrap_or(global_time_secs);

            let ratio_hit = ratio_goal > 0.0 && f64::from(entry.summary().ratio) >= ratio_goal;
            let time_hit = time_goal > 0
                && entry
                    .seeding_started_at
                    .is_some_and(|st| st.elapsed().as_secs() >= time_goal);

            if ratio_hit || time_hit {
                reached.push(entry.stored.id);
            }
        }

        for id in reached {
            match action.as_str() {
                "remove" => {
                    let _ = self.cmd_remove(&[id], false).await;
                }
                "remove-with-data" => {
                    let _ = self.cmd_remove(&[id], true).await;
                }
                _ => {
                    if let Some(entry) = self.entries.get_mut(&id) {
                        let old = entry.effective_state();
                        entry.goal_completed = true;
                        entry.stored.user_paused = true;
                        let _ = self.store.set_user_paused(id, true);
                        let _ = self.engine.pause(&entry.engine_id).await;
                        if let Some(s) = self.engine.snapshot(&entry.engine_id).await {
                            entry.engine_snap = s;
                        }
                        self.emit(Event::TorrentStateChanged {
                            id,
                            old,
                            new: TorrentState::Completed,
                        });
                    }
                }
            }
        }
    }

    async fn enforce_queue(&mut self) {
        let max_dl = self.config.queue.max_active_downloads;
        let max_seed = self.config.queue.max_active_seeds;
        let max_total = self.config.queue.max_active_total;
        let ignore_slow = self.config.queue.ignore_slow_torrents;
        let slow_threshold = parse_rate(&self.config.queue.slow_threshold)
            .ok()
            .flatten()
            .unwrap_or(2048);

        let mut ordered: Vec<(u32, TorrentId)> = self
            .entries
            .values()
            .map(|e| (e.stored.queue_pos, e.stored.id))
            .collect();
        ordered.sort();

        let mut active_dl = 0u32;
        let mut active_seed = 0u32;
        let mut active_total = 0u32;

        for (_, id) in ordered {
            let Some(entry) = self.entries.get(&id) else {
                continue;
            };
            if entry.stored.user_paused
                || entry.goal_completed
                || entry.engine_snap.state == TorrentState::Error
            {
                continue;
            }

            let is_seed = entry.engine_snap.progress >= 1.0
                || entry.engine_snap.state == TorrentState::Seeding;
            let is_slow = ignore_slow
                && entry.engine_snap.down_rate < slow_threshold
                && entry.engine_snap.up_rate < slow_threshold
                && entry.engine_snap.state != TorrentState::Checking
                && (entry.engine_snap.peers > 0 || entry.engine_snap.downloaded_bytes > 0);

            let can_run = if entry.force_active || is_slow {
                true
            } else if is_seed {
                (max_seed == 0 || active_seed < max_seed)
                    && (max_total == 0 || active_total < max_total)
            } else {
                (max_dl == 0 || active_dl < max_dl) && (max_total == 0 || active_total < max_total)
            };

            let eid = entry.engine_id.clone();
            let old_state = entry.effective_state();

            if can_run {
                if !is_slow {
                    active_total += 1;
                    if is_seed {
                        active_seed += 1;
                    } else {
                        active_dl += 1;
                    }
                }
                if entry.queued || entry.engine_snap.state == TorrentState::Paused {
                    let _ = self.engine.resume(&eid).await;
                    let fresh = self.engine.snapshot(&eid).await;
                    if let Some(e) = self.entries.get_mut(&id) {
                        e.queued = false;
                        if let Some(s) = fresh {
                            e.engine_snap = s;
                        }
                        let new_state = e.effective_state();
                        if old_state != new_state {
                            self.emit(Event::TorrentStateChanged {
                                id,
                                old: old_state,
                                new: new_state,
                            });
                        }
                    }
                }
            } else {
                if entry.engine_snap.state != TorrentState::Paused {
                    let _ = self.engine.pause(&eid).await;
                }
                let fresh = self.engine.snapshot(&eid).await;
                if let Some(e) = self.entries.get_mut(&id) {
                    e.queued = true;
                    if let Some(s) = fresh {
                        e.engine_snap = s;
                    }
                    let new_state = e.effective_state();
                    if old_state != new_state {
                        self.emit(Event::TorrentStateChanged {
                            id,
                            old: old_state,
                            new: new_state,
                        });
                    }
                }
            }
        }
    }

    fn resolve_selector(&self, selector: &Selector) -> Result<Vec<TorrentId>, CoreError> {
        match selector {
            Selector::One(id) => {
                if self.entries.contains_key(id) {
                    Ok(vec![*id])
                } else {
                    Err(CoreError::NotFound(format!("torrent {id}")))
                }
            }
            Selector::Many(ids) => {
                let mut out = Vec::with_capacity(ids.len());
                let mut seen = HashSet::new();
                for &id in ids {
                    if !self.entries.contains_key(&id) {
                        return Err(CoreError::NotFound(format!("torrent {id}")));
                    }
                    if seen.insert(id) {
                        out.push(id);
                    }
                }
                Ok(out)
            }
            Selector::HashPrefix(prefix) => {
                let lower = prefix.trim().to_ascii_lowercase();
                if lower.len() < 6 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(CoreError::InvalidInput(format!(
                        "info hash prefix \"{prefix}\" must be at least 6 hexadecimal characters"
                    )));
                }
                let matches: Vec<TorrentId> = self
                    .entries
                    .values()
                    .filter(|e| e.stored.info_hash.starts_with(&lower))
                    .map(|e| e.stored.id)
                    .collect();
                match matches.len() {
                    0 => Err(CoreError::NotFound(format!(
                        "no torrent matching info hash prefix \"{prefix}\""
                    ))),
                    1 => Ok(matches),
                    _ => {
                        let list = matches
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ");
                        Err(CoreError::InvalidInput(format!(
                            "ambiguous info hash prefix \"{prefix}\" matches multiple torrents: {list}"
                        )))
                    }
                }
            }
            Selector::All => {
                let mut ids: Vec<TorrentId> = self.entries.keys().copied().collect();
                ids.sort_unstable();
                Ok(ids)
            }
            Selector::Filter(query) => {
                Ok(self.build_list(query).into_iter().map(|s| s.id).collect())
            }
        }
    }

    fn build_list(&self, query: &ListQuery) -> Vec<TorrentSummary> {
        let filter_lower = query.filter.as_deref().map(str::to_ascii_lowercase);
        let mut items: Vec<TorrentSummary> = self
            .entries
            .values()
            .map(ManagedEntry::summary)
            .filter(|s| {
                if let Some(st) = query.state {
                    if s.state != st {
                        return false;
                    }
                }
                if let Some(lbl) = &query.label {
                    if !s.labels.iter().any(|l| l.eq_ignore_ascii_case(lbl)) {
                        return false;
                    }
                }
                if let Some(needle) = &filter_lower {
                    if !s.name.to_ascii_lowercase().contains(needle) {
                        return false;
                    }
                }
                true
            })
            .collect();

        items.sort_by(|a, b| {
            let ord = match query.sort {
                SortField::Id => a.id.cmp(&b.id),
                SortField::Name => a
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase()),
                SortField::State => format!("{:?}", a.state).cmp(&format!("{:?}", b.state)),
                SortField::Progress => a.progress.total_cmp(&b.progress),
                SortField::Size => a.size.cmp(&b.size),
                SortField::DownRate => a.down_rate.cmp(&b.down_rate),
                SortField::UpRate => a.up_rate.cmp(&b.up_rate),
                SortField::Ratio => a.ratio.total_cmp(&b.ratio),
                SortField::AddedAt => a.added_at.cmp(&b.added_at),
            };
            match query.sort_dir {
                SortDir::Asc => ord,
                SortDir::Desc => ord.reverse(),
            }
        });

        items
    }

    async fn compute_stats(&mut self) -> SessionStats {
        let engine = self.engine.clone();
        let dht_nodes = engine.dht_nodes().await;
        let mut stats = SessionStats {
            dht_nodes,
            free_disk: available_disk_space(&self.config.resolved_download_dir()),
            alt_speed_on: self.alt_speed_on,
            schedule_mode: if self.alt_speed_on {
                "alt".to_owned()
            } else {
                "manual".to_owned()
            },
            uptime: self.started_at.elapsed().as_secs(),
            ..Default::default()
        };

        for entry in self.entries.values() {
            let sum = entry.summary();
            stats.down_rate = stats.down_rate.saturating_add(sum.down_rate);
            stats.up_rate = stats.up_rate.saturating_add(sum.up_rate);
            stats.peers = stats.peers.saturating_add(sum.peers);
            match sum.state {
                TorrentState::Downloading
                | TorrentState::FetchingMetadata
                | TorrentState::Checking => {
                    stats.downloading += 1;
                    stats.active += 1;
                }
                TorrentState::Seeding => {
                    stats.seeding += 1;
                    stats.active += 1;
                }
                TorrentState::Paused | TorrentState::Completed => stats.paused += 1,
                TorrentState::Queued => stats.queued += 1,
                TorrentState::Moving | TorrentState::Error => {}
            }
        }
        stats
    }

    async fn publish_snapshot(&mut self) {
        let stats = self.compute_stats().await;
        self.publish_snapshot_with_stats(stats);
    }

    fn publish_snapshot_with_stats(&self, stats: SessionStats) {
        let torrents = self.build_list(&ListQuery::default());
        let snap = Arc::new(SessionSnapshot {
            seq: self.seq,
            torrents,
            stats,
            config_version: self.config_version,
        });
        let _ = self.snapshot_tx.send(snap);
    }

    fn emit(&mut self, event: Event) {
        self.seq += 1;
        let _ = self.events_tx.send(SequencedEvent {
            seq: self.seq,
            event,
        });
    }
}

impl ManagedEntry {
    fn display_name(&self) -> String {
        self.stored
            .name_override
            .clone()
            .unwrap_or_else(|| self.engine_snap.name.clone())
    }

    fn effective_state(&self) -> TorrentState {
        if self.goal_completed {
            TorrentState::Completed
        } else if self.queued {
            TorrentState::Queued
        } else if self.stored.user_paused && self.engine_snap.state != TorrentState::Error {
            TorrentState::Paused
        } else {
            self.engine_snap.state
        }
    }

    fn summary(&self) -> TorrentSummary {
        let downloaded = self
            .engine_snap
            .downloaded_bytes
            .max(self.stored.downloaded_total);
        let uploaded = self
            .engine_snap
            .uploaded_bytes
            .max(self.stored.uploaded_total);
        let ratio = if downloaded == 0 {
            0.0
        } else {
            uploaded as f32 / downloaded as f32
        };

        TorrentSummary {
            id: self.stored.id,
            info_hash: self.stored.info_hash.clone(),
            name: self.display_name(),
            state: self.effective_state(),
            progress: self.engine_snap.progress,
            size: self.engine_snap.total_bytes,
            downloaded,
            uploaded,
            down_rate: self.engine_snap.down_rate,
            up_rate: self.engine_snap.up_rate,
            eta_secs: self.engine_snap.eta_secs,
            ratio,
            peers: self.engine_snap.peers,
            seeds: self.engine_snap.seeds,
            labels: self.stored.labels.clone(),
            category: self.stored.category.clone(),
            queue_pos: self.stored.queue_pos,
            added_at: self.stored.added_at,
            completed_at: self.stored.completed_at,
            error: self.engine_snap.error.clone(),
        }
    }
}

fn now_unix() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

fn actor_closed<E>(_: E) -> CoreError {
    CoreError::Internal("session actor channel closed".to_owned())
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn validate_tracker_url(raw: &str) -> Result<(), CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput(
            "tracker URL cannot be empty".to_owned(),
        ));
    }
    let parsed = url::Url::parse(trimmed)
        .map_err(|e| CoreError::InvalidInput(format!("invalid tracker URL \"{trimmed}\": {e}")))?;
    if !matches!(parsed.scheme(), "http" | "https" | "udp") {
        return Err(CoreError::InvalidInput(format!(
            "unsupported tracker scheme \"{}\" (expected http, https, or udp)",
            parsed.scheme()
        )));
    }
    Ok(())
}

fn available_disk_space(_path: &Path) -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_engine::FakeEngine;

    fn test_paths(dir: &Path) -> AppPaths {
        AppPaths {
            config_file: dir.join("config.toml"),
            data_dir: dir.join("data"),
            log_dir: dir.join("logs"),
            cache_dir: dir.join("cache"),
            download_dir: dir.join("downloads"),
            socket_path: dir.join("bark.sock"),
            pid_file: dir.join("bark.pid"),
        }
    }

    fn test_config(dir: &Path) -> Config {
        let mut cfg = Config::default();
        cfg.general.download_dir = dir.join("downloads").to_string_lossy().into_owned();
        cfg
    }

    #[tokio::test]
    async fn queueing_limits_extra_torrents() {
        let tmp = tempfile::tempdir().unwrap();
        let mut cfg = test_config(tmp.path());
        cfg.queue.max_active_downloads = 2;
        cfg.queue.max_active_total = 2;
        cfg.queue.ignore_slow_torrents = false;

        let engine = Arc::new(FakeEngine::new());
        let session = Session::open_with_engine(cfg, test_paths(tmp.path()), engine)
            .await
            .unwrap();

        let a1 = session
            .add(
                TorrentSource::Magnet(format!("magnet:?xt=urn:btih:{}", "1".repeat(40))),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let a2 = session
            .add(
                TorrentSource::Magnet(format!("magnet:?xt=urn:btih:{}", "2".repeat(40))),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let a3 = session
            .add(
                TorrentSource::Magnet(format!("magnet:?xt=urn:btih:{}", "3".repeat(40))),
                AddOptions::default(),
            )
            .await
            .unwrap();

        let list = session.list(&ListQuery::default()).await.unwrap();
        let state_of = |id| list.iter().find(|t| t.id == id).unwrap().state;
        assert_eq!(state_of(a1.id), TorrentState::Downloading);
        assert_eq!(state_of(a2.id), TorrentState::Downloading);
        assert_eq!(state_of(a3.id), TorrentState::Queued);

        // Pausing #1 frees a slot so #3 starts downloading.
        session.pause(Selector::One(a1.id)).await.unwrap();
        let list2 = session.list(&ListQuery::default()).await.unwrap();
        let state_of2 = |id| list2.iter().find(|t| t.id == id).unwrap().state;
        assert_eq!(state_of2(a1.id), TorrentState::Paused);
        assert_eq!(state_of2(a3.id), TorrentState::Downloading);

        session.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn duplicate_detection_and_hash_prefix_selector() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = test_config(tmp.path());
        let engine = Arc::new(FakeEngine::new());
        let session = Session::open_with_engine(cfg, test_paths(tmp.path()), engine)
            .await
            .unwrap();

        let magnet = format!("magnet:?xt=urn:btih:{}&dn=Ubuntu", "a1b2c3d4".repeat(5));
        let first = session
            .add(TorrentSource::Magnet(magnet.clone()), AddOptions::default())
            .await
            .unwrap();
        assert!(!first.duplicate);

        let second = session
            .add(TorrentSource::Magnet(magnet), AddOptions::default())
            .await
            .unwrap();
        assert!(second.duplicate);
        assert_eq!(second.id, first.id);

        let resolved = session
            .resolve_selector(Selector::HashPrefix("a1b2c3".to_owned()))
            .await
            .unwrap();
        assert_eq!(resolved, vec![first.id]);

        session.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn startup_reconciles_orphans_and_preserves_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = test_config(tmp.path());
        let paths = test_paths(tmp.path());

        let engine = Arc::new(FakeEngine::new());
        let hash = "deadbeef".repeat(5);
        engine.seed_orphan(&hash, "OrphanISO", paths.download_dir.clone(), false);

        let session = Session::open_with_engine(cfg, paths, engine).await.unwrap();
        let list = session.list(&ListQuery::default()).await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].info_hash, hash);
        assert_eq!(list[0].name, "OrphanISO");

        session.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn allowed_roots_blocks_escape_on_add_and_move() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = test_config(tmp.path());
        let engine = Arc::new(FakeEngine::new());
        let session = Session::open_with_engine(cfg, test_paths(tmp.path()), engine)
            .await
            .unwrap();

        let outside = tmp.path().join("outside");
        let err = session
            .add(
                TorrentSource::Magnet(format!("magnet:?xt=urn:btih:{}", "f".repeat(40))),
                AddOptions {
                    save_path: Some(outside.clone()),
                    ..Default::default()
                },
            )
            .await
            .unwrap_err();
        assert_eq!(err.code(), ErrorCode::PermissionDenied);

        let added = session
            .add(
                TorrentSource::Magnet(format!("magnet:?xt=urn:btih:{}", "e".repeat(40))),
                AddOptions::default(),
            )
            .await
            .unwrap();
        let move_err = session.move_storage(added.id, outside).await.unwrap_err();
        assert_eq!(move_err.code(), ErrorCode::PermissionDenied);

        session.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn rename_and_tracker_overrides_persist() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = test_config(tmp.path());
        let engine = Arc::new(FakeEngine::new());
        let session = Session::open_with_engine(cfg, test_paths(tmp.path()), engine)
            .await
            .unwrap();

        let added = session
            .add(
                TorrentSource::Magnet(format!(
                    "magnet:?xt=urn:btih:{}&dn=OrigName",
                    "7".repeat(40)
                )),
                AddOptions::default(),
            )
            .await
            .unwrap();

        session
            .set_torrent_options(
                added.id,
                TorrentOptionsPatch {
                    name: Some("Custom Display Name".to_owned()),
                    ..Default::default()
                },
            )
            .await
            .unwrap();
        let list = session.list(&ListQuery::default()).await.unwrap();
        assert_eq!(list[0].name, "Custom Display Name");

        session
            .trackers_edit(
                added.id,
                TrackerEdit::Add(vec!["udp://tracker.example.org:6969/announce".to_owned()]),
            )
            .await
            .unwrap();
        let details = session.get(added.id).await.unwrap();
        assert_eq!(details.trackers.len(), 1);
        assert_eq!(
            details.trackers[0].url,
            "udp://tracker.example.org:6969/announce"
        );

        session
            .trackers_edit(
                added.id,
                TrackerEdit::Remove(vec!["udp://tracker.example.org:6969/announce".to_owned()]),
            )
            .await
            .unwrap();
        let details2 = session.get(added.id).await.unwrap();
        assert!(details2.trackers.is_empty());

        session.shutdown().await.unwrap();
    }
}
