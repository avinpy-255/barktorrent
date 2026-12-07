//! TUI application state, Snapshot+Delta reducer (`§7.3`), history (`§13.5`), clipboard, and opener.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use bark_core::config::Config;
use bark_proto::{
    Event, FileEntry, NoticeLevel, SessionSnapshot, SessionStats, SortDir, SortField,
    TorrentDetails, TorrentId, TorrentState, TorrentSummary,
};
use base64::Engine as _;

use crate::tui::theme::Theme;

/// Active UI focus zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    List,
    Prompt,
    Details,
}

/// Details panel tabs (`§13.4`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailsTab {
    Files = 0,
    Peers = 1,
    Trackers = 2,
    Info = 3,
}

impl DetailsTab {
    #[must_use]
    pub fn next(self) -> Self {
        match self {
            Self::Files => Self::Peers,
            Self::Peers => Self::Trackers,
            Self::Trackers => Self::Info,
            Self::Info => Self::Files,
        }
    }

    #[must_use]
    pub fn prev(self) -> Self {
        match self {
            Self::Files => Self::Info,
            Self::Peers => Self::Files,
            Self::Trackers => Self::Peers,
            Self::Info => Self::Trackers,
        }
    }

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Files => "Files",
            Self::Peers => "Peers",
            Self::Trackers => "Trackers",
            Self::Info => "Info",
        }
    }
}

/// Transient notice displayed above the prompt (`§13.9`).
#[derive(Debug, Clone)]
pub struct NoticeMessage {
    pub level: NoticeLevel,
    pub text: String,
    pub created_at: Instant,
    pub sticky_until_key: bool,
}

impl NoticeMessage {
    #[must_use]
    pub fn new(level: NoticeLevel, text: impl Into<String>) -> Self {
        Self {
            level,
            text: text.into(),
            created_at: Instant::now(),
            sticky_until_key: level == NoticeLevel::Error,
        }
    }

    #[must_use]
    pub fn is_expired(&self, now: Instant) -> bool {
        if self.sticky_until_key {
            return false;
        }
        now.saturating_duration_since(self.created_at) > Duration::from_secs(4)
    }
}

/// Active modal dialog overlay (`§13.6`, `§13.7`).
#[derive(Debug, Clone)]
pub enum ActiveDialog {
    /// Remove confirmation offering "Remove" / "Remove and delete files" / "Cancel" (default Cancel = 2).
    ConfirmRemove {
        ids: Vec<TorrentId>,
        names: Vec<String>,
        selected_btn: usize,
    },
    /// Recheck confirmation.
    ConfirmRecheck { ids: Vec<TorrentId>, yes: bool },
    /// `/quit --stop` confirmation.
    ConfirmQuitStop { yes: bool },
    /// Multi-line paste add confirmation (`§13.5`).
    ConfirmMultiPaste { sources: Vec<String>, yes: bool },
    /// Filter popup (`f`, `§13.3`).
    FilterPopup {
        selected_state: usize,
        selected_label: usize,
        column: usize,
        labels: Vec<String>,
    },
    /// Per-torrent rate limit dialog (`l`, `§13.7`).
    LimitPrompt {
        id: TorrentId,
        name: String,
        down_input: String,
        up_input: String,
        field: usize,
    },
    /// File selection add confirmation dialog (`/add <src>` without options, `§13.6`).
    AddFileSelect {
        id: TorrentId,
        name: String,
        files: Vec<FileEntry>,
        selected: HashSet<usize>,
        cursor: usize,
    },
    /// Help overlay (`?` or `/help`).
    HelpOverlay { scroll: u16, filter: Option<String> },
    /// Settings screen (`/config`).
    ConfigOverlay { scroll: u16 },
    /// Web UI info overlay (`/webui`).
    WebUiOverlay,
}

/// Persistent deduplicated prompt history (`§13.5`).
#[derive(Debug, Clone)]
pub struct PromptHistory {
    path: Option<PathBuf>,
    max_entries: usize,
    entries: Vec<String>,
    cursor: Option<usize>,
    draft: String,
}

impl PromptHistory {
    /// Creates an in-memory history (used in unit/snapshot tests).
    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub fn in_memory(max_entries: usize) -> Self {
        Self {
            path: None,
            max_entries: max_entries.max(1),
            entries: Vec::new(),
            cursor: None,
            draft: String::new(),
        }
    }

    /// Loads deduplicated prompt history from `path`.
    #[must_use]
    pub fn load(path: PathBuf, max_entries: usize) -> Self {
        let mut entries = Vec::new();
        if let Ok(raw) = std::fs::read_to_string(&path) {
            for line in raw.lines() {
                let l = line.to_owned();
                if !l.is_empty() && !l.starts_with(' ') && !entries.contains(&l) {
                    entries.push(l);
                }
            }
        }
        if entries.len() > max_entries.max(1) {
            let drain = entries.len() - max_entries.max(1);
            entries.drain(0..drain);
        }
        Self {
            path: Some(path),
            max_entries: max_entries.max(1),
            entries,
            cursor: None,
            draft: String::new(),
        }
    }

    /// Pushes a submitted line (`§13.5`: skips empty lines and lines starting with a space; deduplicates).
    pub fn push(&mut self, line: &str) {
        self.cursor = None;
        self.draft.clear();
        if line.trim().is_empty() || line.starts_with(' ') {
            return;
        }
        self.entries.retain(|e| e != line);
        self.entries.push(line.to_owned());
        if self.entries.len() > self.max_entries {
            let drain = self.entries.len() - self.max_entries;
            self.entries.drain(0..drain);
        }
        if let Some(ref p) = self.path {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::write(p, format!("{}\n", self.entries.join("\n")));
        }
    }

    /// Moves backward (`Up`) in history, preserving the unsent draft.
    pub fn prev(&mut self, current_input: &str) -> Option<String> {
        if self.entries.is_empty() {
            return None;
        }
        let next_idx = match self.cursor {
            None => {
                self.draft = current_input.to_owned();
                self.entries.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.cursor = Some(next_idx);
        self.entries.get(next_idx).cloned()
    }

    /// Moves forward (`Down`) in history, returning to the unsent draft at the end.
    pub fn next(&mut self) -> Option<String> {
        let cur = self.cursor?;
        if cur + 1 < self.entries.len() {
            let next_idx = cur + 1;
            self.cursor = Some(next_idx);
            self.entries.get(next_idx).cloned()
        } else {
            self.cursor = None;
            Some(std::mem::take(&mut self.draft))
        }
    }

    /// Reverse substring search (`Ctrl+R`) returning matching entries newest-first.
    #[must_use]
    pub fn search_reverse(&self, needle: &str) -> Option<&str> {
        let lower = needle.to_ascii_lowercase();
        self.entries
            .iter()
            .rev()
            .find(|e| e.to_ascii_lowercase().contains(&lower))
            .map(String::as_str)
    }

    pub fn reset_cursor(&mut self) {
        self.cursor = None;
        self.draft.clear();
    }

    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub fn entries(&self) -> &[String] {
        &self.entries
    }
}

/// Tab-completion popup state above the prompt (`§13.5`).
#[derive(Debug, Clone, Default)]
pub struct CompletionPopup {
    pub items: Vec<CompletionItem>,
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub insert_text: String,
    pub display: String,
    pub hint: String,
}

/// Complete live state for the interactive TUI.
pub struct TuiState {
    pub config: Config,
    pub theme: Theme,
    pub focus: Focus,
    pub torrents: Vec<TorrentSummary>,
    pub stats: SessionStats,
    pub last_seq: u64,
    pub config_version: u64,
    pub connected: bool,
    pub reconnecting: bool,
    pub selected_id: Option<TorrentId>,
    pub marked: HashSet<TorrentId>,
    pub scroll_offset: usize,
    pub sort_field: SortField,
    pub sort_dir: SortDir,
    pub state_filter: Option<TorrentState>,
    pub label_filter: Option<String>,
    pub name_filter: String,
    pub banner_collapsed: bool,
    pub banner_auto_collapsed: bool,
    pub details_open: bool,
    pub details_tab: DetailsTab,
    pub details: Option<TorrentDetails>,
    pub details_file_cursor: usize,
    pub details_scroll: u16,
    pub notice: Option<NoticeMessage>,
    pub dialog: Option<ActiveDialog>,
    pub history: PromptHistory,
    pub reverse_search: Option<String>,
    pub completion: Option<CompletionPopup>,
    pub spinner_tick: usize,
    pub last_click: Option<(TorrentId, Instant)>,
    pub should_quit: bool,
    pub stop_daemon_on_quit: bool,
}

impl TuiState {
    #[must_use]
    pub fn new(config: Config, theme: Theme, history: PromptHistory) -> Self {
        let banner_collapsed = !config.tui.show_banner;
        Self {
            config,
            theme,
            focus: Focus::List,
            torrents: Vec::new(),
            stats: SessionStats::default(),
            last_seq: 0,
            config_version: 0,
            connected: false,
            reconnecting: false,
            selected_id: None,
            marked: HashSet::new(),
            scroll_offset: 0,
            sort_field: SortField::AddedAt,
            sort_dir: SortDir::Asc,
            state_filter: None,
            label_filter: None,
            name_filter: String::new(),
            banner_collapsed,
            banner_auto_collapsed: false,
            details_open: false,
            details_tab: DetailsTab::Files,
            details: None,
            details_file_cursor: 0,
            details_scroll: 0,
            notice: None,
            dialog: None,
            history,
            reverse_search: None,
            completion: None,
            spinner_tick: 0,
            last_click: None,
            should_quit: false,
            stop_daemon_on_quit: false,
        }
    }

    /// Replaces local state from an initial or lagged [`SessionSnapshot`] (`§7.3`–`§7.4`).
    pub fn apply_snapshot(&mut self, snap: SessionSnapshot) {
        self.last_seq = snap.seq;
        self.config_version = snap.config_version;
        self.torrents = snap.torrents;
        self.stats = snap.stats;
        self.connected = true;
        self.reconnecting = false;

        let valid_ids: HashSet<TorrentId> = self.torrents.iter().map(|t| t.id).collect();
        self.marked.retain(|id| valid_ids.contains(id));
        if let Some(sel) = self.selected_id {
            if !valid_ids.contains(&sel) {
                self.selected_id = None;
            }
        }
        self.ensure_valid_selection();
    }

    /// Applies an incremental [`Event`] from the daemon (`§7.3`).
    pub fn apply_event(&mut self, event: Event) {
        match event {
            Event::Snapshot(snap) => self.apply_snapshot(snap),
            Event::TorrentAdded(summary) => {
                let id = summary.id;
                if let Some(pos) = self.torrents.iter().position(|t| t.id == id) {
                    self.torrents[pos] = summary;
                } else {
                    self.torrents.push(summary);
                }
                if self.selected_id.is_none() {
                    self.selected_id = Some(id);
                }
            }
            Event::TorrentRemoved { id } => {
                self.torrents.retain(|t| t.id != id);
                self.marked.remove(&id);
                if self.selected_id == Some(id) {
                    self.selected_id = None;
                    self.ensure_valid_selection();
                }
                if self.details.as_ref().is_some_and(|d| d.id == id) {
                    self.details = None;
                    self.details_open = false;
                }
            }
            Event::TorrentStateChanged { id, new, .. } => {
                if let Some(t) = self.torrents.iter_mut().find(|t| t.id == id) {
                    t.state = new;
                }
                if let Some(ref mut d) = self.details {
                    if d.id == id {
                        d.state = new;
                    }
                }
            }
            Event::TorrentProgress(deltas) => {
                if deltas.is_empty() {
                    return;
                }
                let by_id: HashMap<TorrentId, usize> = self
                    .torrents
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (t.id, i))
                    .collect();
                for delta in deltas {
                    if let Some(&idx) = by_id.get(&delta.id) {
                        let t = &mut self.torrents[idx];
                        t.progress = delta.progress;
                        t.down_rate = delta.down_rate;
                        t.up_rate = delta.up_rate;
                        t.eta = delta.eta_secs;
                        t.peers = u32::from(delta.peers);
                        t.seeds = u32::from(delta.seeds);
                        t.ratio = delta.ratio;
                    }
                }
            }
            Event::TorrentMetadataReady { id, name, size, .. } => {
                if let Some(t) = self.torrents.iter_mut().find(|t| t.id == id) {
                    t.name = name;
                    t.size = size;
                }
            }
            Event::TorrentCompleted { id } => {
                if let Some(t) = self.torrents.iter_mut().find(|t| t.id == id) {
                    t.progress = 1.0;
                    t.eta = None;
                }
            }
            Event::TorrentError { id, message, .. } => {
                if let Some(t) = self.torrents.iter_mut().find(|t| t.id == id) {
                    t.state = TorrentState::Error;
                    t.error = Some(message.clone());
                }
                self.set_notice(NoticeLevel::Error, format!("Torrent #{id}: {message}"));
            }
            Event::SessionStats(stats) => {
                self.stats = stats;
            }
            Event::AltSpeedChanged(on) => {
                self.stats.alt_speed = on;
            }
            Event::LimitsChanged(_) => {}
            Event::Notice { level, message } => {
                self.set_notice(level, message);
            }
            Event::DaemonShuttingDown => {
                self.connected = false;
                self.reconnecting = true;
                self.set_notice(
                    NoticeLevel::Warning,
                    "Disconnected from daemon — reconnecting…",
                );
            }
        }
    }

    pub fn set_notice(&mut self, level: NoticeLevel, text: impl Into<String>) {
        self.notice = Some(NoticeMessage::new(level, text));
    }

    pub fn clear_sticky_error_on_keypress(&mut self) {
        if self.notice.as_ref().is_some_and(|n| n.sticky_until_key) {
            self.notice = None;
        }
    }

    pub fn expire_notices(&mut self) {
        let now = Instant::now();
        if self.notice.as_ref().is_some_and(|n| n.is_expired(now)) {
            self.notice = None;
        }
    }

    /// Returns filtered and sorted indices into `self.torrents` (`FR-ORG-03`, `FR-ORG-04`).
    #[must_use]
    pub fn visible_indices(&self) -> Vec<usize> {
        let needle = self.name_filter.trim().to_ascii_lowercase();
        let mut indices: Vec<usize> = self
            .torrents
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                if let Some(st) = self.state_filter {
                    if t.state != st {
                        return false;
                    }
                }
                if let Some(ref lbl) = self.label_filter {
                    if !t.labels.iter().any(|l| l.eq_ignore_ascii_case(lbl)) {
                        return false;
                    }
                }
                if !needle.is_empty() && !t.name.to_ascii_lowercase().contains(&needle) {
                    return false;
                }
                true
            })
            .map(|(i, _)| i)
            .collect();

        indices.sort_by(|&ai, &bi| {
            let a = &self.torrents[ai];
            let b = &self.torrents[bi];
            let ord = match self.sort_field {
                SortField::Id => a.id.cmp(&b.id),
                SortField::Name => a
                    .name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase()),
                SortField::Size => a.size.cmp(&b.size),
                SortField::Progress => a
                    .progress
                    .partial_cmp(&b.progress)
                    .unwrap_or(std::cmp::Ordering::Equal),
                SortField::DownRate => a.down_rate.cmp(&b.down_rate),
                SortField::UpRate => a.up_rate.cmp(&b.up_rate),
                SortField::Ratio => a
                    .ratio
                    .partial_cmp(&b.ratio)
                    .unwrap_or(std::cmp::Ordering::Equal),
                SortField::AddedAt => a.added_at.cmp(&b.added_at).then_with(|| a.id.cmp(&b.id)),
                SortField::State => format!("{:?}", a.state).cmp(&format!("{:?}", b.state)),
            };
            match self.sort_dir {
                SortDir::Asc => ord,
                SortDir::Desc => ord.reverse(),
            }
        });
        indices
    }

    pub fn ensure_valid_selection(&mut self) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            self.selected_id = None;
            self.scroll_offset = 0;
            return;
        }
        if let Some(sel) = self.selected_id {
            if visible.iter().any(|&i| self.torrents[i].id == sel) {
                return;
            }
        }
        self.selected_id = Some(self.torrents[visible[0]].id);
    }

    /// Moves selection by `delta` rows (`k`/`j`, `Up`/`Down`, `PgUp`/`PgDn`).
    pub fn move_selection(&mut self, delta: isize) {
        let visible = self.visible_indices();
        if visible.is_empty() {
            self.selected_id = None;
            return;
        }
        let cur_pos = self
            .selected_id
            .and_then(|sid| visible.iter().position(|&i| self.torrents[i].id == sid))
            .unwrap_or(0);
        let next_pos = (cur_pos as isize + delta).clamp(0, (visible.len() - 1) as isize) as usize;
        self.selected_id = Some(self.torrents[visible[next_pos]].id);
        if !self.banner_user_toggled_value() && !self.banner_auto_collapsed {
            self.banner_auto_collapsed = true;
            self.banner_collapsed = true;
        }
    }

    fn banner_user_toggled_value(&self) -> bool {
        !self.config.tui.show_banner
    }

    pub fn jump_top(&mut self) {
        let visible = self.visible_indices();
        if let Some(&first) = visible.first() {
            self.selected_id = Some(self.torrents[first].id);
            self.scroll_offset = 0;
        }
    }

    pub fn jump_bottom(&mut self) {
        let visible = self.visible_indices();
        if let Some(&last) = visible.last() {
            self.selected_id = Some(self.torrents[last].id);
        }
    }

    /// Returns marked torrent IDs, or the currently selected torrent ID (`§13.3`).
    #[must_use]
    pub fn action_target_ids(&self) -> Vec<TorrentId> {
        if !self.marked.is_empty() {
            let mut ids: Vec<TorrentId> = self.marked.iter().copied().collect();
            ids.sort_unstable();
            return ids;
        }
        self.selected_id.into_iter().collect()
    }

    #[must_use]
    pub fn selected_torrent(&self) -> Option<&TorrentSummary> {
        let id = self.selected_id?;
        self.torrents.iter().find(|t| t.id == id)
    }

    #[must_use]
    pub fn distinct_labels(&self) -> Vec<String> {
        let mut set: Vec<String> = self
            .torrents
            .iter()
            .flat_map(|t| t.labels.iter().cloned())
            .collect();
        set.sort();
        set.dedup();
        set
    }

    pub fn cycle_sort_field(&mut self) {
        self.sort_field = match self.sort_field {
            SortField::AddedAt => SortField::Name,
            SortField::Name => SortField::Size,
            SortField::Size => SortField::Progress,
            SortField::Progress => SortField::DownRate,
            SortField::DownRate => SortField::UpRate,
            SortField::UpRate => SortField::Ratio,
            SortField::Ratio => SortField::State,
            SortField::State => SortField::Id,
            SortField::Id => SortField::AddedAt,
        };
    }

    pub fn toggle_sort_dir(&mut self) {
        self.sort_dir = match self.sort_dir {
            SortDir::Asc => SortDir::Desc,
            SortDir::Desc => SortDir::Asc,
        };
    }
}

/// Copies `text` to the clipboard using OSC 52 where supported and `arboard` as fallback (`§13.4`).
pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
    let mut osc_ok = false;
    let term = std::env::var("TERM").unwrap_or_default();
    if !term.eq_ignore_ascii_case("dumb") {
        let encoded = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
        let seq = format!("\x1b]52;c;{encoded}\x07");
        let mut stdout = std::io::stdout();
        if stdout.write_all(seq.as_bytes()).is_ok() && stdout.flush().is_ok() {
            osc_ok = true;
        }
    }

    if let Ok(mut cb) = arboard::Clipboard::new() {
        if cb.set_text(text.to_owned()).is_ok() {
            return Ok(());
        }
    }

    if osc_ok {
        Ok(())
    } else {
        Err("clipboard unavailable".to_owned())
    }
}

/// Opens a file or directory using the OS default handler (`FR-FILE-05`).
pub fn open_with_os(path: &Path) -> Result<(), String> {
    open::that_detached(path).map_err(|e| format!("failed to open {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_summary(id: TorrentId, name: &str, state: TorrentState, down: u64) -> TorrentSummary {
        TorrentSummary {
            id,
            info_hash: format!("{id:040x}"),
            name: name.to_owned(),
            state,
            progress: if state == TorrentState::Seeding {
                1.0
            } else {
                0.5
            },
            size: 1_000_000,
            downloaded: 500_000,
            uploaded: 0,
            down_rate: down,
            up_rate: 0,
            eta: Some(60),
            ratio: 0.0,
            peers: 3,
            seeds: 1,
            labels: vec!["linux".to_owned()],
            category: None,
            queue_pos: id,
            added_at: format!("2026-01-0{id}T00:00:00Z"),
            completed_at: None,
            error: None,
        }
    }

    #[test]
    fn history_skips_leading_space_and_deduplicates() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("history");
        let mut h = PromptHistory::load(path.clone(), 100);
        h.push(" secret");
        h.push("/add a");
        h.push("/list");
        h.push("/add a");
        assert_eq!(h.entries(), &["/list", "/add a"]);
        assert_eq!(h.prev("draft").as_deref(), Some("/add a"));
        assert_eq!(h.prev("").as_deref(), Some("/list"));
        assert_eq!(h.next().as_deref(), Some("/add a"));
        assert_eq!(h.next().as_deref(), Some("draft"));
        assert_eq!(h.search_reverse("lis"), Some("/list"));

        let reloaded = PromptHistory::load(path, 100);
        assert_eq!(reloaded.entries(), &["/list", "/add a"]);
    }

    #[test]
    fn snapshot_and_deltas_keep_state_consistent() {
        let mut state = TuiState::new(
            Config::default(),
            Theme::bark(crate::tui::theme::ColorDepth::Truecolor, true),
            PromptHistory::in_memory(50),
        );
        state.apply_snapshot(SessionSnapshot {
            seq: 1,
            torrents: vec![
                sample_summary(1, "Ubuntu-24.04.iso", TorrentState::Downloading, 1024),
                sample_summary(2, "ArchLinux.iso", TorrentState::Paused, 0),
            ],
            stats: SessionStats::default(),
            config_version: 1,
        });
        assert_eq!(state.visible_indices().len(), 2);

        state.name_filter = "ubuntu".to_owned();
        assert_eq!(state.visible_indices(), vec![0]);

        state.name_filter.clear();
        state.apply_event(Event::TorrentProgress(vec![bark_proto::ProgressDelta {
            id: 1,
            progress: 0.75,
            down_rate: 4096,
            up_rate: 512,
            eta_secs: Some(12),
            peers: 9,
            seeds: 4,
            ratio: 0.25,
        }]));
        assert_eq!(state.torrents[0].progress, 0.75);
        assert_eq!(state.torrents[0].down_rate, 4096);

        state.apply_event(Event::TorrentStateChanged {
            id: 2,
            old: TorrentState::Paused,
            new: TorrentState::Downloading,
        });
        assert_eq!(state.torrents[1].state, TorrentState::Downloading);
    }
}
