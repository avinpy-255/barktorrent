//! Clap CLI command definitions and argument parsers (`§12.1`–`§12.3`).

use std::path::PathBuf;

use bark_core::CoreError;
use bark_proto::{ListQuery, SelectorDto, SortDir, SortField, TorrentId, TorrentState};
use clap::{Args, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;

/// Colour output preference (`§12.1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorChoice {
    /// Auto-detect TTY and `NO_COLOR` / `FORCE_COLOR`.
    Auto,
    /// Always emit ANSI colour codes.
    Always,
    /// Never emit ANSI colour codes.
    Never,
}

/// Bark Torrent — lightweight, free, open-source BitTorrent client.
#[derive(Debug, Parser)]
#[command(
    name = "bark",
    about = "Lightweight, free, open-source BitTorrent client",
    disable_version_flag = true
)]
pub struct Cli {
    /// Emit machine-readable JSON on stdout (`Appendix D`).
    #[arg(long, global = true)]
    pub json: bool,

    /// Disable colour, progress bars, and Unicode box drawing.
    #[arg(long, global = true)]
    pub plain: bool,

    /// Override terminal colour detection.
    #[arg(long, value_enum, default_value_t = ColorChoice::Auto, global = true)]
    pub color: ColorChoice,

    /// Decrease output verbosity.
    #[arg(short, long, global = true)]
    pub quiet: bool,

    /// Increase output verbosity (repeatable).
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    pub verbose: u8,

    /// Use an alternate config file path.
    #[arg(long, value_name = "PATH", global = true)]
    pub config: Option<PathBuf>,

    /// Connect to a specific daemon socket path.
    #[arg(long, value_name = "PATH", global = true)]
    pub socket: Option<PathBuf>,

    /// Fail with `daemon-unavailable` instead of auto-starting the daemon.
    #[arg(long, global = true)]
    pub no_autostart: bool,

    /// Run an in-process session instead of connecting to the background daemon.
    #[arg(long, global = true)]
    pub embedded: bool,

    /// Show the large ASCII dog splash screen on startup.
    #[arg(long)]
    pub splash: bool,

    /// Print version information.
    #[arg(short = 'V', long = "version", global = true)]
    pub version: bool,

    /// Subcommand to execute.
    #[command(subcommand)]
    pub command: Option<Command>,
}

/// Top-level `bark` subcommands (`§12.2`).
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Add one or more torrents (magnet, .torrent file, URL, or '-' for stdin).
    Add(AddArgs),
    /// List torrents in the session.
    #[command(alias = "ls")]
    List(ListArgs),
    /// Show detailed information for one torrent.
    Info(InfoArgs),
    /// Pause selected torrents.
    Pause(SelectArgs),
    /// Resume selected torrents.
    Resume(ResumeArgs),
    /// Remove selected torrents from the session.
    #[command(alias = "rm")]
    Remove(RemoveArgs),
    /// Force piece hash recheck on selected torrents.
    Recheck(SelectArgs),
    /// Move torrent storage data to a new directory.
    Move {
        /// Torrent ID or info hash prefix.
        id: String,
        /// Destination directory path.
        dest: PathBuf,
    },
    /// Rename a torrent's display name without touching files on disk.
    Rename {
        /// Torrent ID or info hash prefix.
        id: String,
        /// New display name.
        name: String,
    },
    /// Inspect or modify file selection and priorities for a torrent.
    Files(FilesArgs),
    /// Change queue position of a torrent.
    Queue {
        /// Torrent ID or info hash prefix.
        id: String,
        /// Queue movement direction.
        #[arg(value_enum)]
        direction: QueueDirArg,
    },
    /// Manage labels on a torrent.
    Label {
        /// Torrent ID or info hash prefix.
        id: String,
        /// Action (`add` or `rm`).
        #[arg(value_enum)]
        action: LabelAction,
        /// Label name.
        label: String,
    },
    /// Inspect or edit trackers on a torrent.
    Trackers {
        /// Torrent ID or info hash prefix.
        id: String,
        /// Optional action (`add` or `rm`).
        #[arg(value_enum)]
        action: Option<TrackerAction>,
        /// Tracker URL when adding or removing.
        url: Option<String>,
    },
    /// Show or set global or per-torrent bandwidth limits.
    Limit(LimitArgs),
    /// Show session-wide statistics.
    Stats {
        /// Refresh continuously in place.
        #[arg(long)]
        watch: bool,
    },
    /// Inspect, validate, or modify configuration.
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Background daemon management.
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
    /// Print shell completion scripts.
    Completions {
        /// Target shell (`bash`, `zsh`, `fish`, `powershell`, `elvish`).
        #[arg(value_enum)]
        shell: Shell,
    },
    /// Run environment, config, daemon, and network diagnostics.
    Doctor {
        /// Write a redacted diagnostic bundle to a file.
        #[arg(long, value_name = "FILE")]
        bundle: Option<PathBuf>,
        /// Do not redact home paths or hashes inside `--bundle`.
        #[arg(long)]
        no_redact: bool,
    },
    /// Back up configuration, database, and engine state to an archive.
    Backup {
        /// Output `.tar.gz` archive path.
        file: PathBuf,
    },
    /// Restore configuration, database, and engine state from a backup archive.
    Restore {
        /// Input archive path.
        file: PathBuf,
        /// Skip confirmation prompt.
        #[arg(short = 'y', long)]
        yes: bool,
    },
}

/// Arguments for `bark add`.
#[derive(Debug, Args)]
pub struct AddArgs {
    /// One or more magnet URIs, `.torrent` paths, HTTP(S) URLs, or `-` for stdin.
    #[arg(required = true)]
    pub sources: Vec<String>,
    /// Override destination save directory.
    #[arg(short = 'o', long = "save-path")]
    pub save_path: Option<PathBuf>,
    /// Add torrents in paused state.
    #[arg(long)]
    pub paused: bool,
    /// Comma-separated file indices or ranges (1-based or 0-based; e.g. `0,2-4`).
    #[arg(long)]
    pub files: Option<String>,
    /// Download pieces sequentially.
    #[arg(long)]
    pub sequential: bool,
    /// Attach one or more labels.
    #[arg(long = "label")]
    pub labels: Vec<String>,
    /// Assign a category.
    #[arg(long)]
    pub category: Option<String>,
    /// Per-torrent download limit (e.g. `2M`, `500K`).
    #[arg(long)]
    pub limit_down: Option<String>,
    /// Per-torrent upload limit.
    #[arg(long)]
    pub limit_up: Option<String>,
    /// Skip initial hash check when supported.
    #[arg(long)]
    pub skip_check: bool,
    /// Block until all added torrents finish downloading.
    #[arg(long)]
    pub wait: bool,
    /// Return exit code 8 if the torrent already exists in the session.
    #[arg(long)]
    pub fail_on_duplicate: bool,
}

/// Arguments for `bark list`.
#[derive(Debug, Args)]
pub struct ListArgs {
    /// Filter by lifecycle state.
    #[arg(long)]
    pub state: Option<String>,
    /// Filter by label.
    #[arg(long)]
    pub label: Option<String>,
    /// Filter by case-insensitive name substring.
    #[arg(long)]
    pub filter: Option<String>,
    /// Sort field (`id`, `name`, `state`, `progress`, `size`, `down`, `up`, `ratio`, `added`), optionally `:desc`.
    #[arg(long, default_value = "id")]
    pub sort: String,
    /// Comma-separated columns to display.
    #[arg(long)]
    pub columns: Option<String>,
    /// Refresh continuously in place.
    #[arg(long)]
    pub watch: bool,
}

/// Arguments for `bark info`.
#[derive(Debug, Args)]
pub struct InfoArgs {
    /// Torrent ID or info hash prefix.
    pub id: String,
    /// Include file list.
    #[arg(long)]
    pub files: bool,
    /// Include connected peers.
    #[arg(long)]
    pub peers: bool,
    /// Include trackers.
    #[arg(long)]
    pub trackers: bool,
    /// Include files, peers, and trackers.
    #[arg(long)]
    pub all: bool,
}

/// Common selector arguments for `pause`, `recheck`.
#[derive(Debug, Args)]
pub struct SelectArgs {
    /// Torrent IDs, ranges (`2-6`), lists (`1,4,7`), or hash prefix (`a1b2c3`).
    pub ids: Option<String>,
    /// Target all torrents.
    #[arg(long)]
    pub all: bool,
    /// Target torrents in a given state.
    #[arg(long)]
    pub state: Option<String>,
    /// Target torrents with a given label.
    #[arg(long)]
    pub label: Option<String>,
}

/// Arguments for `bark resume`.
#[derive(Debug, Args)]
pub struct ResumeArgs {
    /// Selector fields.
    #[command(flatten)]
    pub select: SelectArgs,
    /// Bypass queue slot limits.
    #[arg(long)]
    pub force: bool,
}

/// Arguments for `bark remove`.
#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// Selector fields.
    #[command(flatten)]
    pub select: SelectArgs,
    /// Delete downloaded files and empty Bark directories from disk.
    #[arg(long)]
    pub delete_files: bool,
    /// Skip confirmation prompt.
    #[arg(short = 'y', long)]
    pub yes: bool,
}

/// Arguments for `bark files`.
#[derive(Debug, Args)]
pub struct FilesArgs {
    /// Torrent ID or info hash prefix.
    pub id: String,
    /// Select file indices (e.g. `0,2-3`).
    #[arg(long)]
    pub select: Option<String>,
    /// Deselect (skip) file indices.
    #[arg(long)]
    pub deselect: Option<String>,
    /// Set priority as `<skip|low|normal|high>:<indices>` (e.g. `high:0,1`).
    #[arg(long = "priority")]
    pub priorities: Vec<String>,
}

/// Queue movement direction argument.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum QueueDirArg {
    Up,
    Down,
    Top,
    Bottom,
}

/// Label action.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum LabelAction {
    Add,
    Rm,
}

/// Tracker action.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum TrackerAction {
    Add,
    Rm,
}

/// Arguments for `bark limit`.
#[derive(Debug, Args)]
pub struct LimitArgs {
    /// Direction (`down` or `up`).
    pub direction: Option<String>,
    /// Rate value (e.g. `5M`, `500K`, `unlimited`).
    pub rate: Option<String>,
    /// Apply to a specific torrent instead of global limits.
    #[arg(long)]
    pub torrent: Option<String>,
    /// Modify alternative speed limits instead of primary limits.
    #[arg(long)]
    pub alt: bool,
    /// Turn alternative speed limits on.
    #[arg(long)]
    pub alt_on: bool,
    /// Turn alternative speed limits off.
    #[arg(long)]
    pub alt_off: bool,
}

/// Subcommands for `bark config`.
#[derive(Debug, Subcommand)]
pub enum ConfigAction {
    /// Print a configuration key's value (secrets redacted).
    Get { key: String },
    /// Set a configuration key in `config.toml`, preserving comments.
    Set { key: String, value: String },
    /// Reset a configuration key back to its default.
    Unset { key: String },
    /// Print the entire configuration (secrets redacted).
    List,
    /// Print the active `config.toml` path.
    Path,
    /// Open `config.toml` in `$EDITOR`.
    Edit,
    /// Validate `config.toml` and report any warnings or errors.
    Validate,
}

/// Subcommands for `bark daemon`.
#[derive(Debug, Subcommand)]
pub enum DaemonAction {
    /// Run the daemon in the foreground (for systemd or Docker).
    Run {
        /// Internal log file path used when spawned detached on Windows.
        #[arg(long, hide = true)]
        log_file: Option<PathBuf>,
    },
    /// Start the daemon in the background.
    Start,
    /// Gracefully stop the running daemon.
    Stop,
    /// Restart the background daemon.
    Restart,
    /// Show daemon status, paths, ports, and engine capabilities.
    Status,
    /// Install an OS login service (`systemd --user` / `launchd`).
    Install,
    /// Remove the OS login service.
    Uninstall {
        /// Also delete config, state, logs, and cache after confirmation.
        #[arg(long)]
        purge: bool,
        /// Skip purge confirmation prompt.
        #[arg(short = 'y', long)]
        yes: bool,
    },
    /// Show recent daemon log lines.
    Logs {
        /// Number of trailing lines to print.
        #[arg(short = 'n', long, default_value_t = 50)]
        lines: usize,
    },
}

/// Parses a torrent state string (`fetching-metadata`, `downloading`, `paused`, etc.).
pub fn parse_state(raw: &str) -> Result<TorrentState, CoreError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "fetching-metadata" | "fetching" => Ok(TorrentState::FetchingMetadata),
        "queued" => Ok(TorrentState::Queued),
        "checking" => Ok(TorrentState::Checking),
        "downloading" | "dl" => Ok(TorrentState::Downloading),
        "seeding" | "seed" => Ok(TorrentState::Seeding),
        "paused" => Ok(TorrentState::Paused),
        "completed" | "done" => Ok(TorrentState::Completed),
        "moving" => Ok(TorrentState::Moving),
        "error" | "err" => Ok(TorrentState::Error),
        _ => Err(CoreError::InvalidInput(format!("unknown state \"{raw}\""))),
    }
}

/// Parses a sort specification (`<field>[:asc|desc]`).
pub fn parse_sort_spec(raw: &str) -> Result<(SortField, SortDir), CoreError> {
    let mut parts = raw.split(':');
    let field_raw = parts.next().unwrap_or("id").trim().to_ascii_lowercase();
    let dir_raw = parts.next().map(|s| s.trim().to_ascii_lowercase());
    if parts.next().is_some() {
        return Err(CoreError::InvalidInput(format!(
            "invalid sort spec \"{raw}\""
        )));
    }

    let field = match field_raw.as_str() {
        "id" => SortField::Id,
        "name" => SortField::Name,
        "state" => SortField::State,
        "progress" | "pct" => SortField::Progress,
        "size" => SortField::Size,
        "down" | "down-rate" | "down_rate" => SortField::DownRate,
        "up" | "up-rate" | "up_rate" => SortField::UpRate,
        "ratio" => SortField::Ratio,
        "added" | "added-at" | "added_at" => SortField::AddedAt,
        _ => {
            return Err(CoreError::InvalidInput(format!(
                "unknown sort field \"{field_raw}\""
            )));
        }
    };

    let dir = match dir_raw.as_deref() {
        None | Some("asc") => SortDir::Asc,
        Some("desc") => SortDir::Desc,
        Some(other) => {
            return Err(CoreError::InvalidInput(format!(
                "invalid sort direction \"{other}\": expected asc or desc"
            )));
        }
    };

    Ok((field, dir))
}

/// Parses an ID list/range (`3`, `1,4,7`, `2-6`) or hex info-hash prefix (`a1b2c3`).
pub fn parse_id_or_prefix(raw: &str) -> Result<SelectorDto, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput(
            "torrent selector cannot be empty".to_owned(),
        ));
    }

    // If it contains no commas or dashes and is >= 6 hex chars with at least one alpha hex digit
    // or looks like a hash prefix (not purely small numeric ID), treat as hash prefix if >= 6 chars
    // and non-all-digits, OR all hex with len >= 6? Wait: ID 100000 is 6 digits, so treat as
    // HashPrefix if it contains a-f/A-F (with len >= 6), or parse numeric IDs/ranges first.
    if trimmed.len() >= 6
        && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && trimmed.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return Ok(SelectorDto::HashPrefix(trimmed.to_ascii_lowercase()));
    }

    let mut ids = Vec::new();
    for item in trimmed.split(',') {
        let part = item.trim();
        if part.is_empty() {
            return Err(CoreError::InvalidInput(format!(
                "empty item in selector \"{raw}\""
            )));
        }
        if let Some((start_s, end_s)) = part.split_once('-') {
            let start: TorrentId = start_s.trim().parse().map_err(|_| {
                CoreError::InvalidInput(format!("invalid range start in \"{part}\""))
            })?;
            let end: TorrentId = end_s
                .trim()
                .parse()
                .map_err(|_| CoreError::InvalidInput(format!("invalid range end in \"{part}\"")))?;
            if start > end {
                return Err(CoreError::InvalidInput(format!(
                    "range start {start} exceeds end {end} in \"{part}\""
                )));
            }
            for id in start..=end {
                ids.push(id);
            }
        } else {
            let id: TorrentId = part.parse().map_err(|_| {
                CoreError::InvalidInput(format!(
                    "invalid torrent ID or hash prefix \"{part}\" (hash prefixes require at least 6 hex characters)"
                ))
            })?;
            ids.push(id);
        }
    }

    if ids.len() == 1 {
        Ok(SelectorDto::One(ids[0]))
    } else {
        Ok(SelectorDto::Many(ids))
    }
}

/// Resolves [`SelectArgs`] into a [`SelectorDto`].
pub fn select_args_to_dto(args: &SelectArgs) -> Result<SelectorDto, CoreError> {
    if args.all {
        return Ok(SelectorDto::All);
    }
    if args.state.is_some() || args.label.is_some() {
        let state = args.state.as_deref().map(parse_state).transpose()?;
        return Ok(SelectorDto::Filter(ListQuery {
            state,
            label: args.label.clone(),
            filter: None,
            sort: SortField::Id,
            sort_dir: SortDir::Asc,
        }));
    }
    let raw = args.ids.as_deref().ok_or_else(|| {
        CoreError::InvalidInput("specify torrent IDs, `--all`, `--state`, or `--label`".to_owned())
    })?;
    parse_id_or_prefix(raw)
}

/// Parses comma-separated zero-based file indices or ranges (e.g. `0,2-4`).
pub fn parse_index_list(raw: &str) -> Result<Vec<usize>, CoreError> {
    let mut out = Vec::new();
    for item in raw.split(',') {
        let part = item.trim();
        if part.is_empty() {
            return Err(CoreError::InvalidInput(format!("empty index in \"{raw}\"")));
        }
        if let Some((a, b)) = part.split_once('-') {
            let start: usize = a
                .trim()
                .parse()
                .map_err(|_| CoreError::InvalidInput(format!("invalid file index \"{a}\"")))?;
            let end: usize = b
                .trim()
                .parse()
                .map_err(|_| CoreError::InvalidInput(format!("invalid file index \"{b}\"")))?;
            if start > end {
                return Err(CoreError::InvalidInput(format!(
                    "file range start {start} exceeds end {end}"
                )));
            }
            for i in start..=end {
                if !out.contains(&i) {
                    out.push(i);
                }
            }
        } else {
            let idx: usize = part
                .parse()
                .map_err(|_| CoreError::InvalidInput(format!("invalid file index \"{part}\"")))?;
            if !out.contains(&idx) {
                out.push(idx);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ranges_lists_and_hash_prefixes() {
        assert_eq!(parse_id_or_prefix("3").unwrap(), SelectorDto::One(3));
        assert_eq!(
            parse_id_or_prefix("1,4,7").unwrap(),
            SelectorDto::Many(vec![1, 4, 7])
        );
        assert_eq!(
            parse_id_or_prefix("2-4").unwrap(),
            SelectorDto::Many(vec![2, 3, 4])
        );
        assert_eq!(
            parse_id_or_prefix("a1b2c3").unwrap(),
            SelectorDto::HashPrefix("a1b2c3".to_owned())
        );
        assert!(parse_id_or_prefix("a1b2").is_err());
    }

    #[test]
    fn parses_sort_specs() {
        assert_eq!(
            parse_sort_spec("down:desc").unwrap(),
            (SortField::DownRate, SortDir::Desc)
        );
        assert_eq!(
            parse_sort_spec("name").unwrap(),
            (SortField::Name, SortDir::Asc)
        );
        assert!(parse_sort_spec("badfield").is_err());
    }
}
