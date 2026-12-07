//! SQLite state persistence (`bark.db`, `§10.2`–`§10.3`).

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension};

use crate::CoreError;

/// Persistent metadata record for a torrent stored in `bark.db`.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredTorrent {
    /// User-facing numeric ID (`AUTOINCREMENT`, never reused after deletion).
    pub id: u32,
    /// Hex-encoded info hash (lowercase).
    pub info_hash: String,
    /// Optional user display name override.
    pub name_override: Option<String>,
    /// Directory where torrent data is saved.
    pub save_path: PathBuf,
    /// Optional category name.
    pub category: Option<String>,
    /// 1-based queue position.
    pub queue_pos: u32,
    /// Whether the torrent was explicitly paused by the user.
    pub user_paused: bool,
    /// Whether sequential piece order is enabled.
    pub sequential: bool,
    /// Per-torrent download limit in bytes/sec.
    pub limit_down: Option<u64>,
    /// Per-torrent upload limit in bytes/sec.
    pub limit_up: Option<u64>,
    /// Per-torrent maximum peer count.
    pub max_peers: Option<u32>,
    /// Per-torrent share ratio stop goal.
    pub ratio_goal: Option<f64>,
    /// Per-torrent seeding duration goal in seconds.
    pub seed_time_goal: Option<u64>,
    /// Intake source (`magnet` | `file` | `url` | `rss` | `watch` | `adopted`).
    pub source: String,
    /// Unix timestamp (seconds) when the torrent was added.
    pub added_at: i64,
    /// Unix timestamp (seconds) when the torrent completed, if any.
    pub completed_at: Option<i64>,
    /// Cumulative uploaded bytes across sessions.
    pub uploaded_total: u64,
    /// Cumulative downloaded bytes across sessions.
    pub downloaded_total: u64,
    /// Attached labels.
    pub labels: Vec<String>,
}

/// Parameters for inserting a newly added torrent into `bark.db`.
#[derive(Debug, Clone)]
pub struct NewStoredTorrent {
    /// Hex-encoded info hash.
    pub info_hash: String,
    /// Optional display name override.
    pub name_override: Option<String>,
    /// Save path on disk.
    pub save_path: PathBuf,
    /// Optional category name.
    pub category: Option<String>,
    /// Whether added in paused state.
    pub user_paused: bool,
    /// Whether sequential downloading is enabled.
    pub sequential: bool,
    /// Per-torrent download limit in bytes/sec.
    pub limit_down: Option<u64>,
    /// Per-torrent upload limit in bytes/sec.
    pub limit_up: Option<u64>,
    /// Per-torrent peer limit.
    pub max_peers: Option<u32>,
    /// Per-torrent ratio goal.
    pub ratio_goal: Option<f64>,
    /// Per-torrent seed time goal in seconds.
    pub seed_time_goal: Option<u64>,
    /// Intake source (`magnet`, `file`, `url`, `rss`, `watch`, `adopted`).
    pub source: String,
    /// Unix timestamp when added.
    pub added_at: i64,
    /// Initial labels.
    pub labels: Vec<String>,
}

/// SQLite-backed metadata store for Bark Torrent (`bark.db`).
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens or creates `bark.db` at `path`, enables WAL mode and foreign keys,
    /// optionally runs `PRAGMA integrity_check`, and applies schema migrations.
    ///
    /// If `check_integrity` is true and the database is corrupt, the corrupt file
    /// is moved aside to `bark.db.corrupt-<ts>` and a fresh database is created (`§10.3`).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] or [`CoreError::Internal`] on filesystem or SQLite failures.
    pub fn open(path: &Path, check_integrity: bool) -> Result<(Self, Option<String>), CoreError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let mut warning = None;
        if check_integrity && path.exists() {
            match Self::verify_file_integrity(path) {
                Ok(true) => {}
                Ok(false) | Err(_) => {
                    let ts = time::OffsetDateTime::now_utc().unix_timestamp();
                    let backup = path.with_file_name(format!("bark.db.corrupt-{ts}"));
                    std::fs::rename(path, &backup)?;
                    warning = Some(format!(
                        "corrupt database moved to {}; torrent list will be rebuilt from engine state (labels, RSS history, and stats from the old file were lost)",
                        backup.display()
                    ));
                }
            }
        }

        let conn = Connection::open(path).map_err(sqlite_err)?;
        Self::configure_pragmas(&conn)?;
        Self::migrate(&conn)?;

        Ok((Self { conn }, warning))
    }

    /// Opens an in-memory SQLite database for unit tests.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Internal`] if initialization fails.
    pub fn open_in_memory() -> Result<Self, CoreError> {
        let conn = Connection::open_in_memory().map_err(sqlite_err)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(sqlite_err)?;
        Self::migrate(&conn)?;
        Ok(Self { conn })
    }

    fn verify_file_integrity(path: &Path) -> Result<bool, CoreError> {
        let conn = Connection::open(path).map_err(sqlite_err)?;
        let res: String = conn
            .query_row("PRAGMA integrity_check;", [], |r| r.get(0))
            .map_err(sqlite_err)?;
        Ok(res.eq_ignore_ascii_case("ok"))
    }

    fn configure_pragmas(conn: &Connection) -> Result<(), CoreError> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            ",
        )
        .map_err(sqlite_err)
    }

    fn migrate(conn: &Connection) -> Result<(), CoreError> {
        let version: i64 = conn
            .query_row("PRAGMA user_version;", [], |r| r.get(0))
            .map_err(sqlite_err)?;

        if version < 1 {
            conn.execute_batch(
                "
                BEGIN;
                CREATE TABLE IF NOT EXISTS categories (
                    name TEXT PRIMARY KEY,
                    save_path TEXT NOT NULL
                );
                CREATE TABLE IF NOT EXISTS torrents (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    info_hash TEXT NOT NULL UNIQUE,
                    name_override TEXT,
                    save_path TEXT NOT NULL,
                    category TEXT REFERENCES categories(name) ON DELETE SET NULL,
                    queue_pos INTEGER NOT NULL,
                    user_paused INTEGER NOT NULL DEFAULT 0,
                    sequential INTEGER NOT NULL DEFAULT 0,
                    limit_down INTEGER,
                    limit_up INTEGER,
                    max_peers INTEGER,
                    ratio_goal REAL,
                    seed_time_goal INTEGER,
                    source TEXT NOT NULL,
                    added_at INTEGER NOT NULL,
                    completed_at INTEGER,
                    uploaded_total INTEGER NOT NULL DEFAULT 0,
                    downloaded_total INTEGER NOT NULL DEFAULT 0
                );
                CREATE TABLE IF NOT EXISTS torrent_labels (
                    torrent_id INTEGER NOT NULL REFERENCES torrents(id) ON DELETE CASCADE,
                    label TEXT NOT NULL,
                    PRIMARY KEY (torrent_id, label)
                );
                CREATE TABLE IF NOT EXISTS rss_feeds (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    url TEXT NOT NULL UNIQUE,
                    name TEXT,
                    interval_secs INTEGER NOT NULL DEFAULT 900,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    etag TEXT,
                    last_modified TEXT,
                    last_checked INTEGER,
                    last_error TEXT
                );
                CREATE TABLE IF NOT EXISTS rss_rules (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL,
                    enabled INTEGER NOT NULL DEFAULT 1,
                    feed_ids TEXT NOT NULL,
                    include_re TEXT NOT NULL,
                    exclude_re TEXT,
                    episode_filter TEXT,
                    smart_episode INTEGER NOT NULL DEFAULT 1,
                    save_path TEXT,
                    category TEXT,
                    labels TEXT,
                    add_paused INTEGER NOT NULL DEFAULT 0,
                    last_match INTEGER
                );
                CREATE TABLE IF NOT EXISTS rss_history (
                    feed_id INTEGER NOT NULL,
                    guid TEXT NOT NULL,
                    title TEXT,
                    matched_rule INTEGER,
                    episode_key TEXT,
                    seen_at INTEGER NOT NULL,
                    PRIMARY KEY (feed_id, guid)
                );
                CREATE TABLE IF NOT EXISTS schedule (
                    day INTEGER NOT NULL,
                    hour INTEGER NOT NULL,
                    mode TEXT NOT NULL,
                    PRIMARY KEY (day, hour)
                );
                CREATE TABLE IF NOT EXISTS api_tokens (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    name TEXT NOT NULL,
                    hash TEXT NOT NULL,
                    read_only INTEGER NOT NULL,
                    created_at INTEGER,
                    last_used INTEGER
                );
                CREATE TABLE IF NOT EXISTS stats_daily (
                    day TEXT PRIMARY KEY,
                    downloaded INTEGER,
                    uploaded INTEGER
                );
                CREATE TABLE IF NOT EXISTS session_meta (
                    key TEXT PRIMARY KEY,
                    value TEXT NOT NULL
                );
                PRAGMA user_version = 2;
                COMMIT;
                ",
            )
            .map_err(sqlite_err)?;
        } else if version < 2 {
            conn.execute_batch(
                "
                BEGIN;
                CREATE TABLE IF NOT EXISTS torrent_trackers (
                    torrent_id INTEGER NOT NULL REFERENCES torrents(id) ON DELETE CASCADE,
                    url TEXT NOT NULL,
                    op TEXT NOT NULL CHECK (op IN ('add', 'rm')),
                    PRIMARY KEY (torrent_id, url)
                );
                PRAGMA user_version = 2;
                COMMIT;
                ",
            )
            .map_err(sqlite_err)?;
        }

        // Ensure torrent_trackers exists for fresh v2 schema initialized above.
        conn.execute(
            "CREATE TABLE IF NOT EXISTS torrent_trackers (
                torrent_id INTEGER NOT NULL REFERENCES torrents(id) ON DELETE CASCADE,
                url TEXT NOT NULL,
                op TEXT NOT NULL CHECK (op IN ('add', 'rm')),
                PRIMARY KEY (torrent_id, url)
            );",
            [],
        )
        .map_err(sqlite_err)?;

        Ok(())
    }

    /// Marks whether the current daemon shutdown state is clean (`"clean"`) or active (`"dirty"`).
    pub fn set_shutdown_state(&self, clean: bool) -> Result<(), CoreError> {
        let val = if clean { "clean" } else { "dirty" };
        self.conn
            .execute(
                "INSERT INTO session_meta (key, value) VALUES ('shutdown_state', ?1)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value;",
                params![val],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Returns true if the previous shutdown was unclean (or unknown on an existing DB).
    pub fn was_unclean_shutdown(&self) -> Result<bool, CoreError> {
        let val: Option<String> = self
            .conn
            .query_row(
                "SELECT value FROM session_meta WHERE key = 'shutdown_state';",
                [],
                |r| r.get(0),
            )
            .optional()
            .map_err(sqlite_err)?;
        Ok(matches!(val.as_deref(), Some("dirty")))
    }

    /// Inserts a new torrent row and returns its assigned `TorrentId` (`AUTOINCREMENT`).
    pub fn insert_torrent(&mut self, item: &NewStoredTorrent) -> Result<StoredTorrent, CoreError> {
        let tx = self.conn.transaction().map_err(sqlite_err)?;

        if let Some(cat) = item.category.as_deref() {
            tx.execute(
                "INSERT OR IGNORE INTO categories (name, save_path) VALUES (?1, ?2);",
                params![cat, item.save_path.to_string_lossy().as_ref()],
            )
            .map_err(sqlite_err)?;
        }

        let next_q: i64 = tx
            .query_row(
                "SELECT COALESCE(MAX(queue_pos), 0) + 1 FROM torrents;",
                [],
                |r| r.get(0),
            )
            .map_err(sqlite_err)?;

        tx.execute(
            "INSERT INTO torrents (
                info_hash, name_override, save_path, category, queue_pos,
                user_paused, sequential, limit_down, limit_up, max_peers,
                ratio_goal, seed_time_goal, source, added_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14);",
            params![
                item.info_hash.to_ascii_lowercase(),
                item.name_override,
                item.save_path.to_string_lossy().as_ref(),
                item.category,
                next_q,
                i64::from(item.user_paused),
                i64::from(item.sequential),
                item.limit_down.map(|v| v as i64),
                item.limit_up.map(|v| v as i64),
                item.max_peers.map(i64::from),
                item.ratio_goal,
                item.seed_time_goal.map(|v| v as i64),
                item.source,
                item.added_at,
            ],
        )
        .map_err(sqlite_err)?;

        let id = tx.last_insert_rowid() as u32;
        for label in &item.labels {
            let trimmed = label.trim();
            if !trimmed.is_empty() {
                tx.execute(
                    "INSERT OR IGNORE INTO torrent_labels (torrent_id, label) VALUES (?1, ?2);",
                    params![i64::from(id), trimmed],
                )
                .map_err(sqlite_err)?;
            }
        }

        tx.commit().map_err(sqlite_err)?;
        self.get_torrent(id)?
            .ok_or_else(|| CoreError::Internal("inserted torrent missing".to_owned()))
    }

    /// Loads all torrents ordered by `queue_pos ASC, id ASC`.
    pub fn list_torrents(&self) -> Result<Vec<StoredTorrent>, CoreError> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, info_hash, name_override, save_path, category, queue_pos,
                        user_paused, sequential, limit_down, limit_up, max_peers,
                        ratio_goal, seed_time_goal, source, added_at, completed_at,
                        uploaded_total, downloaded_total
                 FROM torrents
                 ORDER BY queue_pos ASC, id ASC;",
            )
            .map_err(sqlite_err)?;

        let rows = stmt
            .query_map([], row_to_stored_torrent)
            .map_err(sqlite_err)?;

        let mut out = Vec::new();
        for r in rows {
            let mut item = r.map_err(sqlite_err)?;
            item.labels = self.get_labels(item.id)?;
            out.push(item);
        }
        Ok(out)
    }

    /// Fetches a single torrent by `TorrentId`.
    pub fn get_torrent(&self, id: u32) -> Result<Option<StoredTorrent>, CoreError> {
        let item = self
            .conn
            .query_row(
                "SELECT id, info_hash, name_override, save_path, category, queue_pos,
                        user_paused, sequential, limit_down, limit_up, max_peers,
                        ratio_goal, seed_time_goal, source, added_at, completed_at,
                        uploaded_total, downloaded_total
                 FROM torrents WHERE id = ?1;",
                params![i64::from(id)],
                row_to_stored_torrent,
            )
            .optional()
            .map_err(sqlite_err)?;

        match item {
            Some(mut t) => {
                t.labels = self.get_labels(t.id)?;
                Ok(Some(t))
            }
            None => Ok(None),
        }
    }

    /// Fetches a single torrent by hex info hash.
    pub fn get_by_info_hash(&self, info_hash: &str) -> Result<Option<StoredTorrent>, CoreError> {
        let item = self
            .conn
            .query_row(
                "SELECT id, info_hash, name_override, save_path, category, queue_pos,
                        user_paused, sequential, limit_down, limit_up, max_peers,
                        ratio_goal, seed_time_goal, source, added_at, completed_at,
                        uploaded_total, downloaded_total
                 FROM torrents WHERE info_hash = ?1;",
                params![info_hash.to_ascii_lowercase()],
                row_to_stored_torrent,
            )
            .optional()
            .map_err(sqlite_err)?;

        match item {
            Some(mut t) => {
                t.labels = self.get_labels(t.id)?;
                Ok(Some(t))
            }
            None => Ok(None),
        }
    }

    /// Deletes a torrent row (retiring its ID permanently thanks to `AUTOINCREMENT`).
    pub fn delete_torrent(&self, id: u32) -> Result<(), CoreError> {
        self.conn
            .execute(
                "DELETE FROM torrents WHERE id = ?1;",
                params![i64::from(id)],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Updates `user_paused`.
    pub fn set_user_paused(&self, id: u32, paused: bool) -> Result<(), CoreError> {
        self.conn
            .execute(
                "UPDATE torrents SET user_paused = ?2 WHERE id = ?1;",
                params![i64::from(id), i64::from(paused)],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Updates `save_path`.
    pub fn set_save_path(&self, id: u32, save_path: &Path) -> Result<(), CoreError> {
        self.conn
            .execute(
                "UPDATE torrents SET save_path = ?2 WHERE id = ?1;",
                params![i64::from(id), save_path.to_string_lossy().as_ref()],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Updates `name_override`.
    pub fn set_name_override(&self, id: u32, name: Option<&str>) -> Result<(), CoreError> {
        self.conn
            .execute(
                "UPDATE torrents SET name_override = ?2 WHERE id = ?1;",
                params![i64::from(id), name],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Updates `sequential`.
    pub fn set_sequential(&self, id: u32, sequential: bool) -> Result<(), CoreError> {
        self.conn
            .execute(
                "UPDATE torrents SET sequential = ?2 WHERE id = ?1;",
                params![i64::from(id), i64::from(sequential)],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Updates per-torrent rate limits.
    pub fn set_limits(
        &self,
        id: u32,
        limit_down: Option<u64>,
        limit_up: Option<u64>,
    ) -> Result<(), CoreError> {
        self.conn
            .execute(
                "UPDATE torrents SET limit_down = ?2, limit_up = ?3 WHERE id = ?1;",
                params![
                    i64::from(id),
                    limit_down.map(|v| v as i64),
                    limit_up.map(|v| v as i64),
                ],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Updates cumulative byte totals and optional completion timestamp.
    pub fn update_totals(
        &self,
        id: u32,
        downloaded_total: u64,
        uploaded_total: u64,
        completed_at: Option<i64>,
    ) -> Result<(), CoreError> {
        self.conn
            .execute(
                "UPDATE torrents
                 SET downloaded_total = ?2, uploaded_total = ?3,
                     completed_at = COALESCE(completed_at, ?4)
                 WHERE id = ?1;",
                params![
                    i64::from(id),
                    downloaded_total as i64,
                    uploaded_total as i64,
                    completed_at,
                ],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Persists updated queue positions for all torrents.
    pub fn update_queue_positions(&mut self, ordered_ids: &[u32]) -> Result<(), CoreError> {
        let tx = self.conn.transaction().map_err(sqlite_err)?;
        for (idx, &id) in ordered_ids.iter().enumerate() {
            tx.execute(
                "UPDATE torrents SET queue_pos = ?2 WHERE id = ?1;",
                params![i64::from(id), (idx + 1) as i64],
            )
            .map_err(sqlite_err)?;
        }
        tx.commit().map_err(sqlite_err)?;
        Ok(())
    }

    /// Adds a label to a torrent.
    pub fn add_label(&self, id: u32, label: &str) -> Result<(), CoreError> {
        let trimmed = label.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput("label cannot be empty".to_owned()));
        }
        self.conn
            .execute(
                "INSERT OR IGNORE INTO torrent_labels (torrent_id, label) VALUES (?1, ?2);",
                params![i64::from(id), trimmed],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    /// Removes a label from a torrent.
    pub fn remove_label(&self, id: u32, label: &str) -> Result<(), CoreError> {
        self.conn
            .execute(
                "DELETE FROM torrent_labels WHERE torrent_id = ?1 AND label = ?2;",
                params![i64::from(id), label.trim()],
            )
            .map_err(sqlite_err)?;
        Ok(())
    }

    fn get_labels(&self, id: u32) -> Result<Vec<String>, CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT label FROM torrent_labels WHERE torrent_id = ?1 ORDER BY label ASC;")
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map(params![i64::from(id)], |r| r.get::<_, String>(0))
            .map_err(sqlite_err)?;
        let mut labels = Vec::new();
        for r in rows {
            labels.push(r.map_err(sqlite_err)?);
        }
        Ok(labels)
    }

    /// Persists tracker additions and removals for a torrent (`FR-LIFE-10`).
    pub fn edit_trackers(
        &mut self,
        id: u32,
        add: &[String],
        remove: &[String],
    ) -> Result<(), CoreError> {
        let tx = self.conn.transaction().map_err(sqlite_err)?;
        for raw_url in add {
            let trimmed = raw_url.trim();
            if !trimmed.is_empty() {
                tx.execute(
                    "INSERT INTO torrent_trackers (torrent_id, url, op) VALUES (?1, ?2, 'add')
                     ON CONFLICT(torrent_id, url) DO UPDATE SET op = 'add';",
                    params![i64::from(id), trimmed],
                )
                .map_err(sqlite_err)?;
            }
        }
        for raw_url in remove {
            let trimmed = raw_url.trim();
            if !trimmed.is_empty() {
                tx.execute(
                    "INSERT INTO torrent_trackers (torrent_id, url, op) VALUES (?1, ?2, 'rm')
                     ON CONFLICT(torrent_id, url) DO UPDATE SET op = 'rm';",
                    params![i64::from(id), trimmed],
                )
                .map_err(sqlite_err)?;
            }
        }
        tx.commit().map_err(sqlite_err)?;
        Ok(())
    }

    /// Returns `(added_urls, removed_urls)` persisted for `id`.
    pub fn list_tracker_overrides(&self, id: u32) -> Result<(Vec<String>, Vec<String>), CoreError> {
        let mut stmt = self
            .conn
            .prepare("SELECT url, op FROM torrent_trackers WHERE torrent_id = ?1 ORDER BY url ASC;")
            .map_err(sqlite_err)?;
        let rows = stmt
            .query_map(params![i64::from(id)], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(sqlite_err)?;
        let mut added = Vec::new();
        let mut removed = Vec::new();
        for row in rows {
            let (url, op) = row.map_err(sqlite_err)?;
            if op == "rm" {
                removed.push(url);
            } else {
                added.push(url);
            }
        }
        Ok((added, removed))
    }
}

fn row_to_stored_torrent(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredTorrent> {
    let save_raw: String = row.get(3)?;
    Ok(StoredTorrent {
        id: row.get::<_, i64>(0)? as u32,
        info_hash: row.get(1)?,
        name_override: row.get(2)?,
        save_path: PathBuf::from(save_raw),
        category: row.get(4)?,
        queue_pos: row.get::<_, i64>(5)? as u32,
        user_paused: row.get::<_, i64>(6)? != 0,
        sequential: row.get::<_, i64>(7)? != 0,
        limit_down: row.get::<_, Option<i64>>(8)?.map(|v| v.max(0) as u64),
        limit_up: row.get::<_, Option<i64>>(9)?.map(|v| v.max(0) as u64),
        max_peers: row.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u32),
        ratio_goal: row.get(11)?,
        seed_time_goal: row.get::<_, Option<i64>>(12)?.map(|v| v.max(0) as u64),
        source: row.get(13)?,
        added_at: row.get(14)?,
        completed_at: row.get(15)?,
        uploaded_total: row.get::<_, i64>(16)?.max(0) as u64,
        downloaded_total: row.get::<_, i64>(17)?.max(0) as u64,
        labels: Vec::new(),
    })
}

fn sqlite_err(err: rusqlite::Error) -> CoreError {
    CoreError::Internal(format!("sqlite error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn torrent_ids_are_never_reused_after_delete() {
        let mut store = Store::open_in_memory().unwrap();
        let t1 = store
            .insert_torrent(&NewStoredTorrent {
                info_hash: "aaaa".repeat(10),
                name_override: None,
                save_path: PathBuf::from("/tmp/dl"),
                category: None,
                user_paused: false,
                sequential: false,
                limit_down: None,
                limit_up: None,
                max_peers: None,
                ratio_goal: None,
                seed_time_goal: None,
                source: "magnet".to_owned(),
                added_at: 1000,
                labels: vec!["linux".to_owned()],
            })
            .unwrap();
        assert_eq!(t1.id, 1);
        assert_eq!(t1.labels, vec!["linux"]);

        store.delete_torrent(t1.id).unwrap();

        let t2 = store
            .insert_torrent(&NewStoredTorrent {
                info_hash: "bbbb".repeat(10),
                name_override: None,
                save_path: PathBuf::from("/tmp/dl"),
                category: None,
                user_paused: false,
                sequential: false,
                limit_down: None,
                limit_up: None,
                max_peers: None,
                ratio_goal: None,
                seed_time_goal: None,
                source: "file".to_owned(),
                added_at: 1001,
                labels: Vec::new(),
            })
            .unwrap();
        assert_eq!(t2.id, 2);
    }
}
