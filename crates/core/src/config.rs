//! Configuration schema, validation, environment overrides, and `toml_edit` updates (`§11`).

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item, Table};

use crate::paths::expand_tilde;
use crate::units::{parse_duration_secs, parse_rate, UnitSystem};
use crate::CoreError;

/// Current configuration schema version.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// Full `config.toml` schema (`§11.2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Configuration schema version for future migrations.
    pub schema_version: u32,
    /// General behaviour and paths.
    pub general: GeneralConfig,
    /// Bandwidth and connection limits.
    pub limits: LimitsConfig,
    /// Queueing thresholds.
    pub queue: QueueConfig,
    /// Seeding stop goals.
    pub seeding: SeedingConfig,
    /// Network protocol and port configuration.
    pub network: NetworkConfig,
    /// Peer and tracker proxy settings.
    pub proxy: ProxyConfig,
    /// IP blocklist settings.
    pub ipfilter: IpFilterConfig,
    /// Bandwidth scheduler toggle.
    pub scheduler: SchedulerConfig,
    /// RSS polling settings.
    pub rss: RssConfig,
    /// Local HTTP streaming server settings.
    pub streaming: StreamingConfig,
    /// Remote Web UI and REST API settings.
    pub webui: WebUiConfig,
    /// Interactive TUI preferences.
    pub tui: TuiConfig,
    /// Logging configuration.
    pub log: LogConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            general: GeneralConfig::default(),
            limits: LimitsConfig::default(),
            queue: QueueConfig::default(),
            seeding: SeedingConfig::default(),
            network: NetworkConfig::default(),
            proxy: ProxyConfig::default(),
            ipfilter: IpFilterConfig::default(),
            scheduler: SchedulerConfig::default(),
            rss: RssConfig::default(),
            streaming: StreamingConfig::default(),
            webui: WebUiConfig::default(),
            tui: TuiConfig::default(),
            log: LogConfig::default(),
        }
    }
}

/// `[general]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneralConfig {
    /// Default download directory (`~` expanded at runtime).
    pub download_dir: String,
    /// Optional incomplete downloads directory (empty = same as `download_dir`).
    pub incomplete_dir: String,
    /// Explicit writable roots (`SEC-05`); empty = `download_dir` + category paths.
    pub allowed_roots: Vec<String>,
    /// Start newly added torrents paused.
    pub start_paused: bool,
    /// Ask confirmation before destructive removal.
    pub confirm_remove: bool,
    /// Append `.part` suffix to incomplete files.
    pub part_suffix: bool,
    /// Optional watch folder path (empty = disabled).
    pub watch_dir: String,
    /// Action after adding a watched `.torrent` (`move` | `delete`).
    pub watch_after_add: String,
    /// Argv array executed on completion (`%N`, `%F`, `%D`, `%I`, `%L`).
    pub on_complete_cmd: Vec<String>,
    /// Argv array executed for antivirus scan hook (`FR-INT-05`).
    pub scan_cmd: Vec<String>,
    /// Enable desktop notifications from the daemon.
    pub notify_desktop: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            download_dir: "~/Downloads".to_owned(),
            incomplete_dir: String::new(),
            allowed_roots: Vec::new(),
            start_paused: false,
            confirm_remove: true,
            part_suffix: false,
            watch_dir: String::new(),
            watch_after_add: "move".to_owned(),
            on_complete_cmd: Vec::new(),
            scan_cmd: Vec::new(),
            notify_desktop: false,
        }
    }
}

/// `[limits]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitsConfig {
    /// Global download rate limit (e.g. `"5M"`, `"unlimited"`).
    pub download: String,
    /// Global upload rate limit.
    pub upload: String,
    /// Alt-speed download rate limit.
    pub alt_download: String,
    /// Alt-speed upload rate limit.
    pub alt_upload: String,
    /// Maximum global peer connections.
    pub max_peers_global: u32,
    /// Maximum peer connections per torrent.
    pub max_peers_torrent: u32,
    /// Maximum half-open connections.
    pub max_half_open: u32,
    /// Upload slots per torrent.
    pub upload_slots_torrent: u32,
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            download: "unlimited".to_owned(),
            upload: "unlimited".to_owned(),
            alt_download: "1M".to_owned(),
            alt_upload: "200K".to_owned(),
            max_peers_global: 500,
            max_peers_torrent: 80,
            max_half_open: 50,
            upload_slots_torrent: 8,
        }
    }
}

/// `[queue]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueConfig {
    /// Maximum concurrently downloading torrents.
    pub max_active_downloads: u32,
    /// Maximum concurrently seeding torrents.
    pub max_active_seeds: u32,
    /// Maximum total active torrents.
    pub max_active_total: u32,
    /// Whether slow torrents skip queue slots.
    pub ignore_slow_torrents: bool,
    /// Rate threshold below which a torrent is considered slow.
    pub slow_threshold: String,
}

impl Default for QueueConfig {
    fn default() -> Self {
        Self {
            max_active_downloads: 5,
            max_active_seeds: 5,
            max_active_total: 10,
            ignore_slow_torrents: true,
            slow_threshold: "2K".to_owned(),
        }
    }
}

/// `[seeding]` configuration section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SeedingConfig {
    /// Global share ratio stop goal (`0.0` = disabled).
    pub ratio_goal: f64,
    /// Global seeding time goal duration (e.g. `"48h"`, `"0"` = disabled).
    pub seed_time_goal: String,
    /// Action when seeding goal is met (`pause` | `remove` | `remove-with-data`).
    pub goal_action: String,
}

impl Default for SeedingConfig {
    fn default() -> Self {
        Self {
            ratio_goal: 0.0,
            seed_time_goal: "0".to_owned(),
            goal_action: "pause".to_owned(),
        }
    }
}

/// `[network]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkConfig {
    /// Listening port (`0` = choose random in `[port_min, port_max]`).
    pub port: u16,
    /// Minimum port for random port selection.
    pub port_min: u16,
    /// Maximum port for random port selection.
    pub port_max: u16,
    /// Enable UPnP / NAT-PMP port mapping.
    pub upnp: bool,
    /// Enable DHT (BEP 5).
    pub dht: bool,
    /// Enable Peer Exchange (BEP 11).
    pub pex: bool,
    /// Enable Local Service Discovery (BEP 14).
    pub lsd: bool,
    /// Enable uTP (BEP 29).
    pub utp: bool,
    /// Protocol encryption mode (`prefer` | `require` | `disable`).
    pub encryption: String,
    /// Enable IPv6 peers and listeners.
    pub ipv6: bool,
    /// Bind interface name or IP address (empty = all interfaces).
    pub interface: String,
    /// Pause all traffic if the bound interface goes down.
    pub kill_switch: bool,
    /// Optional external IP reported to trackers.
    pub announce_ip: String,
}

impl Default for NetworkConfig {
    fn default() -> Self {
        Self {
            port: 0,
            port_min: 49160,
            port_max: 65534,
            upnp: true,
            dht: true,
            pex: true,
            lsd: true,
            utp: true,
            encryption: "prefer".to_owned(),
            ipv6: true,
            interface: String::new(),
            kill_switch: false,
            announce_ip: String::new(),
        }
    }
}

/// `[proxy]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    /// Proxy type (`none` | `socks5` | `http`).
    #[serde(rename = "type")]
    pub proxy_type: String,
    /// Proxy hostname or IP.
    pub host: String,
    /// Proxy port.
    pub port: u16,
    /// Optional proxy username.
    pub username: String,
    /// Optional proxy password (redacted from logs/`config get`).
    pub password: String,
    /// Route peer traffic through the proxy.
    pub proxy_peers: bool,
    /// Route tracker requests through the proxy.
    pub proxy_trackers: bool,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            proxy_type: "none".to_owned(),
            host: String::new(),
            port: 0,
            username: String::new(),
            password: String::new(),
            proxy_peers: true,
            proxy_trackers: true,
        }
    }
}

/// `[ipfilter]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IpFilterConfig {
    /// Enable IP blocklist filtering.
    pub enabled: bool,
    /// Local blocklist file path.
    pub path: String,
    /// Optional remote blocklist URL.
    pub url: String,
    /// Remote blocklist refresh interval.
    pub update_interval: String,
    /// Also apply blocklist to tracker connections.
    pub apply_to_trackers: bool,
}

impl Default for IpFilterConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            path: String::new(),
            url: String::new(),
            update_interval: "7d".to_owned(),
            apply_to_trackers: false,
        }
    }
}

/// `[scheduler]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SchedulerConfig {
    /// Enable weekly bandwidth schedule.
    pub enabled: bool,
}

/// `[rss]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RssConfig {
    /// Enable background RSS polling.
    pub enabled: bool,
    /// Default poll interval.
    pub default_interval: String,
    /// Maximum items retained per feed refresh.
    pub max_items_per_feed: u32,
}

impl Default for RssConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            default_interval: "15m".to_owned(),
            max_items_per_feed: 200,
        }
    }
}

/// `[streaming]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamingConfig {
    /// HTTP bind address for streaming server.
    pub bind: String,
    /// HTTP port (`0` = ephemeral).
    pub port: u16,
    /// Read-ahead buffer window.
    pub readahead: String,
    /// Player command argv (empty = OS default handler).
    pub player: Vec<String>,
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1".to_owned(),
            port: 0,
            readahead: "32M".to_owned(),
            player: Vec::new(),
        }
    }
}

/// `[webui]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WebUiConfig {
    /// Enable remote Web UI and REST API server.
    pub enabled: bool,
    /// Socket address to bind (`ip:port`).
    pub bind: String,
    /// Argon2id password hash (write-only).
    pub password_hash: String,
    /// Optional TLS certificate path.
    pub tls_cert: String,
    /// Optional TLS private key path.
    pub tls_key: String,
    /// Auto-generate a self-signed certificate when TLS cert/key are unset.
    pub self_signed: bool,
    /// Extra allowed `Host` header values.
    pub allowed_hosts: Vec<String>,
}

impl Default for WebUiConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: "127.0.0.1:8960".to_owned(),
            password_hash: String::new(),
            tls_cert: String::new(),
            tls_key: String::new(),
            self_signed: true,
            allowed_hosts: Vec::new(),
        }
    }
}

/// `[tui]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TuiConfig {
    /// Theme name (`bark` | `bark-light` | `mono` | custom path).
    pub theme: String,
    /// Colour depth override (`auto` | `truecolor` | `256` | `16` | `never`).
    pub color: String,
    /// Refresh interval in milliseconds.
    pub refresh_ms: u64,
    /// Show the collapsible dog banner.
    pub show_banner: bool,
    /// Show the large ASCII dog splash on first run.
    pub splash_on_first_run: bool,
    /// Maximum prompt history lines saved.
    pub history_size: usize,
    /// Display units (`binary` | `decimal`).
    pub units: String,
    /// Enable mouse capture in the TUI (`§13.10`).
    #[serde(default = "default_true")]
    pub mouse: bool,
    /// Custom list-mode key bindings (`§13.7`), e.g. `pause = "p"`.
    #[serde(default)]
    pub keys: BTreeMap<String, String>,
}

fn default_true() -> bool {
    true
}

impl Default for TuiConfig {
    fn default() -> Self {
        Self {
            theme: "bark".to_owned(),
            color: "auto".to_owned(),
            refresh_ms: 1000,
            show_banner: true,
            splash_on_first_run: true,
            history_size: 1000,
            units: "binary".to_owned(),
            mouse: true,
            keys: BTreeMap::new(),
        }
    }
}

/// `[log]` configuration section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LogConfig {
    /// Default tracing log level (`error` | `warn` | `info` | `debug` | `trace`).
    pub level: String,
    /// Maximum rotated log files retained.
    pub max_files: usize,
    /// Maximum log file size before rotation.
    pub max_size: String,
    /// Output format (`text` | `json`).
    pub format: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: "info".to_owned(),
            max_files: 7,
            max_size: "10M".to_owned(),
            format: "text".to_owned(),
        }
    }
}

/// Outcome of loading and validating a `config.toml` file.
#[derive(Debug, Clone)]
pub struct LoadedConfig {
    /// Validated configuration with environment overrides applied.
    pub config: Config,
    /// Non-fatal warnings (for example unknown keys with "did you mean ...?").
    pub warnings: Vec<String>,
}

/// Result of modifying a configuration key in `config.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigSetOutcome {
    /// Dotted key that was updated.
    pub key: String,
    /// Whether the daemon must be restarted for the change to take effect.
    pub restart_required: bool,
}

const KNOWN_TOP_KEYS: &[&str] = &[
    "schema_version",
    "general",
    "limits",
    "queue",
    "seeding",
    "network",
    "proxy",
    "ipfilter",
    "scheduler",
    "rss",
    "streaming",
    "webui",
    "tui",
    "log",
];

fn known_section_keys(section: &str) -> &'static [&'static str] {
    match section {
        "general" => &[
            "download_dir",
            "incomplete_dir",
            "allowed_roots",
            "start_paused",
            "confirm_remove",
            "part_suffix",
            "watch_dir",
            "watch_after_add",
            "on_complete_cmd",
            "scan_cmd",
            "notify_desktop",
        ],
        "limits" => &[
            "download",
            "upload",
            "alt_download",
            "alt_upload",
            "max_peers_global",
            "max_peers_torrent",
            "max_half_open",
            "upload_slots_torrent",
        ],
        "queue" => &[
            "max_active_downloads",
            "max_active_seeds",
            "max_active_total",
            "ignore_slow_torrents",
            "slow_threshold",
        ],
        "seeding" => &["ratio_goal", "seed_time_goal", "goal_action"],
        "network" => &[
            "port",
            "port_min",
            "port_max",
            "upnp",
            "dht",
            "pex",
            "lsd",
            "utp",
            "encryption",
            "ipv6",
            "interface",
            "kill_switch",
            "announce_ip",
        ],
        "proxy" => &[
            "type",
            "host",
            "port",
            "username",
            "password",
            "proxy_peers",
            "proxy_trackers",
        ],
        "ipfilter" => &[
            "enabled",
            "path",
            "url",
            "update_interval",
            "apply_to_trackers",
        ],
        "scheduler" => &["enabled"],
        "rss" => &["enabled", "default_interval", "max_items_per_feed"],
        "streaming" => &["bind", "port", "readahead", "player"],
        "webui" => &[
            "enabled",
            "bind",
            "password_hash",
            "tls_cert",
            "tls_key",
            "self_signed",
            "allowed_hosts",
        ],
        "tui" => &[
            "theme",
            "color",
            "refresh_ms",
            "show_banner",
            "splash_on_first_run",
            "history_size",
            "units",
            "mouse",
            "keys",
        ],
        "log" => &["level", "max_files", "max_size", "format"],
        _ => &[],
    }
}

impl Config {
    /// Loads `config.toml` from `path` (or defaults if missing), applies `BARK_<SECTION>_<KEY>`
    /// environment overrides, and validates all fields (`§11.1`–`§11.3`).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] with key/line details on malformed TOML or invalid values.
    pub fn load(path: &Path) -> Result<LoadedConfig, CoreError> {
        let mut warnings = Vec::new();
        let (mut cfg, doc) = if path.exists() {
            let raw = std::fs::read_to_string(path)?;
            let doc = raw.parse::<DocumentMut>().map_err(|e| {
                CoreError::InvalidInput(format!("invalid TOML in {}: {e}", path.display()))
            })?;
            collect_unknown_key_warnings(&doc, &mut warnings);
            let parsed: Config = toml::from_str(&raw).map_err(|e| {
                let line_hint = e
                    .span()
                    .map(|s| format!(" at line {}", line_number_for_offset(&raw, s.start)))
                    .unwrap_or_default();
                CoreError::InvalidInput(format!(
                    "invalid config value in {}{line_hint}: {}",
                    path.display(),
                    e.message()
                ))
            })?;
            (parsed, Some(doc))
        } else {
            (Config::default(), None)
        };

        cfg.apply_env_overrides()?;
        cfg.validate_with_doc(doc.as_ref(), path)?;

        Ok(LoadedConfig {
            config: cfg,
            warnings,
        })
    }

    /// Saves the configuration atomically (`temp -> sync_all -> rename`) with `0600`
    /// permissions on Unix (`NFR-15`, `SEC-08`).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] or [`CoreError::Internal`] if serialization or atomic write fails.
    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        let rendered = toml::to_string_pretty(self)
            .map_err(|e| CoreError::Internal(format!("failed to serialize config: {e}")))?;
        write_atomic_private(path, rendered.as_bytes())
    }

    /// Returns a copy of this config with sensitive secrets masked (`SEC-08`).
    #[must_use]
    pub fn redacted(&self) -> Self {
        let mut copy = self.clone();
        if !copy.proxy.password.is_empty() {
            copy.proxy.password = "***".to_owned();
        }
        if !copy.webui.password_hash.is_empty() {
            copy.webui.password_hash = "***".to_owned();
        }
        copy
    }

    /// Resolves the effective download directory with `~` expanded.
    #[must_use]
    pub fn resolved_download_dir(&self) -> PathBuf {
        expand_tilde(&self.general.download_dir)
    }

    /// Resolves the effective allowed writable roots (`SEC-05`).
    #[must_use]
    pub fn resolved_allowed_roots(&self) -> Vec<PathBuf> {
        if self.general.allowed_roots.is_empty() {
            let mut roots = vec![self.resolved_download_dir()];
            if !self.general.incomplete_dir.is_empty() {
                roots.push(expand_tilde(&self.general.incomplete_dir));
            }
            if !self.general.watch_dir.is_empty() {
                roots.push(expand_tilde(&self.general.watch_dir));
            }
            roots
        } else {
            self.general
                .allowed_roots
                .iter()
                .map(|r| expand_tilde(r))
                .collect()
        }
    }

    /// Returns the configured display unit system (`binary` or `decimal`).
    #[must_use]
    pub fn unit_system(&self) -> UnitSystem {
        if self.tui.units.eq_ignore_ascii_case("decimal") {
            UnitSystem::Decimal
        } else {
            UnitSystem::Binary
        }
    }

    /// Validates all field values, including line numbers if `doc` is available.
    pub fn validate(&self) -> Result<(), CoreError> {
        self.validate_with_doc(None, Path::new("config.toml"))
    }

    fn validate_with_doc(&self, doc: Option<&DocumentMut>, path: &Path) -> Result<(), CoreError> {
        if self.schema_version != CONFIG_SCHEMA_VERSION {
            return Err(CoreError::InvalidInput(format!(
                "unsupported schema_version {} (expected {CONFIG_SCHEMA_VERSION})",
                self.schema_version
            )));
        }

        // Validate rate expressions.
        for (key, val) in [
            ("limits.download", &self.limits.download),
            ("limits.upload", &self.limits.upload),
            ("limits.alt_download", &self.limits.alt_download),
            ("limits.alt_upload", &self.limits.alt_upload),
            ("queue.slow_threshold", &self.queue.slow_threshold),
            ("streaming.readahead", &self.streaming.readahead),
            ("log.max_size", &self.log.max_size),
        ] {
            if let Err(e) = parse_rate(val) {
                return Err(format_key_error(key, &e.to_string(), doc, path));
            }
        }

        // Validate duration expressions.
        for (key, val) in [
            ("seeding.seed_time_goal", &self.seeding.seed_time_goal),
            ("ipfilter.update_interval", &self.ipfilter.update_interval),
            ("rss.default_interval", &self.rss.default_interval),
        ] {
            if let Err(e) = parse_duration_secs(val) {
                return Err(format_key_error(key, &e.to_string(), doc, path));
            }
        }

        if self.network.port_min > self.network.port_max {
            return Err(format_key_error(
                "network.port_min",
                "port_min must be <= port_max",
                doc,
                path,
            ));
        }

        if !matches!(
            self.network.encryption.as_str(),
            "prefer" | "require" | "disable"
        ) {
            return Err(format_key_error(
                "network.encryption",
                "expected one of: prefer, require, disable",
                doc,
                path,
            ));
        }

        if !matches!(self.proxy.proxy_type.as_str(), "none" | "socks5" | "http") {
            return Err(format_key_error(
                "proxy.type",
                "expected one of: none, socks5, http",
                doc,
                path,
            ));
        }

        if !matches!(
            self.seeding.goal_action.as_str(),
            "pause" | "remove" | "remove-with-data"
        ) {
            return Err(format_key_error(
                "seeding.goal_action",
                "expected one of: pause, remove, remove-with-data",
                doc,
                path,
            ));
        }

        if !matches!(self.general.watch_after_add.as_str(), "move" | "delete") {
            return Err(format_key_error(
                "general.watch_after_add",
                "expected one of: move, delete",
                doc,
                path,
            ));
        }

        if self.tui.theme.trim().is_empty() {
            return Err(format_key_error(
                "tui.theme",
                "expected \"bark\", \"bark-light\", \"mono\", or a theme file path",
                doc,
                path,
            ));
        }

        if !matches!(
            self.tui.color.as_str(),
            "auto" | "truecolor" | "256" | "16" | "never"
        ) {
            return Err(format_key_error(
                "tui.color",
                "expected one of: auto, truecolor, 256, 16, never",
                doc,
                path,
            ));
        }

        if !matches!(self.tui.units.as_str(), "binary" | "decimal") {
            return Err(format_key_error(
                "tui.units",
                "expected one of: binary, decimal",
                doc,
                path,
            ));
        }

        if !matches!(self.log.format.as_str(), "text" | "json") {
            return Err(format_key_error(
                "log.format",
                "expected one of: text, json",
                doc,
                path,
            ));
        }

        Ok(())
    }

    fn apply_env_overrides(&mut self) -> Result<(), CoreError> {
        apply_env_str("BARK_GENERAL_DOWNLOAD_DIR", &mut self.general.download_dir);
        apply_env_str("BARK_LIMITS_DOWNLOAD", &mut self.limits.download);
        apply_env_str("BARK_LIMITS_UPLOAD", &mut self.limits.upload);
        apply_env_str("BARK_LIMITS_ALT_DOWNLOAD", &mut self.limits.alt_download);
        apply_env_str("BARK_LIMITS_ALT_UPLOAD", &mut self.limits.alt_upload);
        apply_env_parse("BARK_NETWORK_PORT", &mut self.network.port)?;
        apply_env_parse("BARK_NETWORK_UPNP", &mut self.network.upnp)?;
        apply_env_parse("BARK_NETWORK_DHT", &mut self.network.dht)?;
        apply_env_parse("BARK_NETWORK_UTP", &mut self.network.utp)?;
        apply_env_str("BARK_NETWORK_INTERFACE", &mut self.network.interface);
        apply_env_parse("BARK_NETWORK_KILL_SWITCH", &mut self.network.kill_switch)?;
        apply_env_str("BARK_LOG_LEVEL", &mut self.log.level);
        apply_env_str("BARK_TUI_THEME", &mut self.tui.theme);
        apply_env_str("BARK_TUI_COLOR", &mut self.tui.color);
        apply_env_str("BARK_TUI_UNITS", &mut self.tui.units);
        apply_env_parse("BARK_TUI_MOUSE", &mut self.tui.mouse)?;
        Ok(())
    }

    /// Reads a dotted configuration key with secrets redacted (`SEC-08`).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::InvalidInput`] if the key does not exist.
    pub fn get_key_json(&self, dotted_key: &str) -> Result<serde_json::Value, CoreError> {
        let redacted = self.redacted();
        let val = serde_json::to_value(redacted)
            .map_err(|e| CoreError::Internal(format!("config serialization failed: {e}")))?;

        let mut cursor = &val;
        for part in dotted_key.split('.') {
            cursor = cursor.get(part).ok_or_else(|| {
                CoreError::InvalidInput(format!("unknown config key \"{dotted_key}\""))
            })?;
        }
        Ok(cursor.clone())
    }
}

/// Updates a dotted configuration key in `path` using `toml_edit` while preserving
/// existing comments and formatting (`§11.3`).
///
/// # Errors
///
/// Returns [`CoreError::InvalidInput`] if the key is unknown or the resulting config is invalid.
pub fn set_config_key(
    path: &Path,
    dotted_key: &str,
    raw_value: &str,
) -> Result<ConfigSetOutcome, CoreError> {
    let mut parts = dotted_key.split('.');
    let section = parts
        .next()
        .ok_or_else(|| CoreError::InvalidInput("empty config key".to_owned()))?;
    let key = parts.next().ok_or_else(|| {
        CoreError::InvalidInput(format!(
            "config key \"{dotted_key}\" must be in <section>.<key> form"
        ))
    })?;
    let subkey = parts.next();
    if parts.next().is_some() || (subkey.is_some() && !(section == "tui" && key == "keys")) {
        return Err(CoreError::InvalidInput(format!(
            "config key \"{dotted_key}\" has too many segments"
        )));
    }

    let valid_keys = known_section_keys(section);
    if valid_keys.is_empty() {
        let suggestion = closest_match(section, KNOWN_TOP_KEYS);
        let hint = suggestion
            .map(|s| format!(" (did you mean \"{s}\"?)"))
            .unwrap_or_default();
        return Err(CoreError::InvalidInput(format!(
            "unknown config section \"{section}\"{hint}"
        )));
    }
    if !valid_keys.contains(&key) {
        let suggestion = closest_match(key, valid_keys);
        let hint = suggestion
            .map(|s| format!(" (did you mean \"{section}.{s}\"?)"))
            .unwrap_or_default();
        return Err(CoreError::InvalidInput(format!(
            "unknown config key \"{dotted_key}\"{hint}"
        )));
    }

    let base_raw = if path.exists() {
        std::fs::read_to_string(path)?
    } else {
        toml::to_string_pretty(&Config::default())
            .map_err(|e| CoreError::Internal(format!("failed to serialize default config: {e}")))?
    };

    let mut doc = base_raw
        .parse::<DocumentMut>()
        .map_err(|e| CoreError::InvalidInput(format!("invalid TOML in config: {e}")))?;

    if !doc.contains_key(section) {
        doc[section] = Item::Table(Table::new());
    }
    let parsed_item = parse_toml_value_item(raw_value);
    if let Some(sk) = subkey {
        if doc[section].get(key).is_none() {
            doc[section][key] = Item::Table(Table::new());
        }
        doc[section][key][sk] = parsed_item;
    } else {
        doc[section][key] = parsed_item;
    }

    let candidate_raw = doc.to_string();
    let candidate_cfg: Config = toml::from_str(&candidate_raw).map_err(|e| {
        CoreError::InvalidInput(format!(
            "invalid value \"{raw_value}\" for {dotted_key}: {}",
            e.message()
        ))
    })?;
    candidate_cfg.validate_with_doc(Some(&doc), path)?;

    write_atomic_private(path, candidate_raw.as_bytes())?;

    let restart_required = matches!(
        dotted_key,
        "network.port"
            | "network.port_min"
            | "network.port_max"
            | "network.interface"
            | "network.ipv6"
            | "webui.bind"
            | "webui.tls_cert"
            | "webui.tls_key"
            | "streaming.bind"
            | "streaming.port"
    );

    Ok(ConfigSetOutcome {
        key: dotted_key.to_owned(),
        restart_required,
    })
}

/// Resets a dotted configuration key in `path` back to its default value (`bark config unset`).
///
/// # Errors
///
/// Returns [`CoreError::InvalidInput`] if the key is unknown.
pub fn unset_config_key(path: &Path, dotted_key: &str) -> Result<ConfigSetOutcome, CoreError> {
    let mut parts = dotted_key.split('.');
    let section = parts
        .next()
        .ok_or_else(|| CoreError::InvalidInput("empty config key".to_owned()))?;
    let key = parts.next().ok_or_else(|| {
        CoreError::InvalidInput(format!(
            "config key \"{dotted_key}\" must be in <section>.<key> form"
        ))
    })?;
    let subkey = parts.next();
    if parts.next().is_some()
        || !known_section_keys(section).contains(&key)
        || (subkey.is_some() && !(section == "tui" && key == "keys"))
    {
        return Err(CoreError::InvalidInput(format!(
            "unknown config key \"{dotted_key}\""
        )));
    }

    if path.exists() {
        let raw = std::fs::read_to_string(path)?;
        let mut doc = raw
            .parse::<DocumentMut>()
            .map_err(|e| CoreError::InvalidInput(format!("invalid TOML in config: {e}")))?;
        if let Some(table) = doc.get_mut(section).and_then(Item::as_table_mut) {
            if let Some(sk) = subkey {
                if let Some(keys_tbl) = table.get_mut(key).and_then(Item::as_table_mut) {
                    keys_tbl.remove(sk);
                }
            } else {
                table.remove(key);
            }
        }
        write_atomic_private(path, doc.to_string().as_bytes())?;
    }

    Ok(ConfigSetOutcome {
        key: dotted_key.to_owned(),
        restart_required: matches!(
            dotted_key,
            "network.port" | "network.interface" | "webui.bind" | "streaming.bind"
        ),
    })
}

fn parse_toml_value_item(raw: &str) -> Item {
    if let Ok(parsed_doc) = format!("v = {raw}").parse::<DocumentMut>() {
        if let Some(item) = parsed_doc.get("v") {
            return item.clone();
        }
    }
    toml_edit::value(raw)
}

fn apply_env_str(var: &str, target: &mut String) {
    if let Ok(v) = std::env::var(var) {
        if !v.is_empty() {
            *target = v;
        }
    }
}

fn apply_env_parse<T: std::str::FromStr>(var: &str, target: &mut T) -> Result<(), CoreError>
where
    T::Err: std::fmt::Display,
{
    if let Ok(v) = std::env::var(var) {
        if !v.is_empty() {
            *target = v.parse::<T>().map_err(|e| {
                CoreError::InvalidInput(format!("invalid env override {var}=\"{v}\": {e}"))
            })?;
        }
    }
    Ok(())
}

fn collect_unknown_key_warnings(doc: &DocumentMut, warnings: &mut Vec<String>) {
    for (top_key, item) in doc.iter() {
        if !KNOWN_TOP_KEYS.contains(&top_key) {
            let suggestion = closest_match(top_key, KNOWN_TOP_KEYS)
                .map(|s| format!(" (did you mean \"{s}\"?)"))
                .unwrap_or_default();
            warnings.push(format!("unknown config section \"{top_key}\"{suggestion}"));
            continue;
        }
        if let Some(table) = item.as_table() {
            let valid = known_section_keys(top_key);
            for (sub_key, _) in table.iter() {
                if !valid.contains(&sub_key) {
                    let suggestion = closest_match(sub_key, valid)
                        .map(|s| format!(" (did you mean \"{top_key}.{s}\"?)"))
                        .unwrap_or_default();
                    warnings.push(format!(
                        "unknown config key \"{top_key}.{sub_key}\"{suggestion}"
                    ));
                }
            }
        }
    }
}

fn format_key_error(key: &str, msg: &str, doc: Option<&DocumentMut>, path: &Path) -> CoreError {
    let line_note = doc
        .and_then(|d| {
            let mut parts = key.split('.');
            let sec = parts.next()?;
            let sub = parts.next()?;
            d.get(sec)?.as_table()?.get(sub)?.span().map(|span| {
                format!(
                    " (line ~{})",
                    line_number_for_offset(&d.to_string(), span.start)
                )
            })
        })
        .unwrap_or_default();
    CoreError::InvalidInput(format!(
        "invalid config key \"{key}\" in {}{line_note}: {msg}",
        path.display()
    ))
}

fn line_number_for_offset(src: &str, offset: usize) -> usize {
    src[..offset.min(src.len())]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1
}

fn closest_match<'a>(needle: &str, haystack: &[&'a str]) -> Option<&'a str> {
    haystack
        .iter()
        .map(|&cand| (levenshtein(needle, cand), cand))
        .filter(|(dist, _)| *dist <= 4)
        .min_by_key(|(dist, _)| *dist)
        .map(|(_, cand)| cand)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b_chars.len()).collect();
    let mut curr = vec![0; b_chars.len() + 1];

    for (i, &ca) in a_chars.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &cb) in b_chars.iter().enumerate() {
            let cost = usize::from(ca != cb);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[b_chars.len()]
}

fn write_atomic_private(path: &Path, contents: &[u8]) -> Result<(), CoreError> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent)?;

    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config.toml".to_owned());
    let tmp_path = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));

    {
        let mut file = std::fs::File::create(&tmp_path)?;
        set_private_file_mode(&file)?;
        file.write_all(contents)?;
        file.sync_all()?;
    }

    std::fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(unix)]
fn set_private_file_mode(file: &std::fs::File) -> Result<(), CoreError> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_private_file_mode(_file: &std::fs::File) -> Result<(), CoreError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_key_suggests_nearest_valid_key() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        std::fs::write(&cfg_path, "[limits]\ndownlod = \"5M\"\n").unwrap();

        let loaded = Config::load(&cfg_path).unwrap();
        assert_eq!(loaded.warnings.len(), 1);
        assert!(loaded.warnings[0].contains("limits.download"));
    }

    #[test]
    fn invalid_rate_reports_key_and_line() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        std::fs::write(&cfg_path, "[limits]\ndownload = \"fast\"\n").unwrap();

        let err = Config::load(&cfg_path).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("limits.download"));
    }

    #[test]
    fn set_config_key_preserves_comments() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");
        std::fs::write(
            &cfg_path,
            "# My Bark config\n[limits]\ndownload = \"unlimited\" # keep comment\n",
        )
        .unwrap();

        let outcome = set_config_key(&cfg_path, "limits.download", "5M").unwrap();
        assert!(!outcome.restart_required);

        let updated = std::fs::read_to_string(&cfg_path).unwrap();
        assert!(updated.contains("# My Bark config"));
        assert!(updated.contains("download = \"5M\""));
    }

    #[test]
    fn redacted_masks_secrets() {
        let mut cfg = Config::default();
        cfg.proxy.password = "supersecret".to_owned();
        cfg.webui.password_hash = "$argon2id$abc".to_owned();
        let red = cfg.redacted();
        assert_eq!(red.proxy.password, "***");
        assert_eq!(red.webui.password_hash, "***");
    }

    #[test]
    fn tui_keys_and_mouse_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg_path = tmp.path().join("config.toml");

        set_config_key(&cfg_path, "tui.mouse", "false").unwrap();
        set_config_key(&cfg_path, "tui.keys.pause", "\"x\"").unwrap();

        let loaded = Config::load(&cfg_path).unwrap();
        assert!(loaded.warnings.is_empty());
        assert!(!loaded.config.tui.mouse);
        assert_eq!(
            loaded.config.tui.keys.get("pause").map(String::as_str),
            Some("x")
        );

        unset_config_key(&cfg_path, "tui.keys.pause").unwrap();
        let loaded2 = Config::load(&cfg_path).unwrap();
        assert!(!loaded2.config.tui.keys.contains_key("pause"));
    }
}
