//! Terminal output formatting, TTY/colour detection, tables, and JSON rendering (`§12.4`–`§12.7`, `Appendix D`).

use std::io::{IsTerminal, Write};

use bark_core::{format_bytes, format_eta, format_rate, format_rate_limit, UnitSystem};
use bark_proto::{
    AddOutcome, BulkActionResult, DaemonStatus, ErrorCode, ErrorPayload, SessionStats,
    TorrentDetails, TorrentSummary,
};

use crate::commands::ColorChoice;

/// Effective output mode resolved from CLI flags, `NO_COLOR`/`FORCE_COLOR`, and TTY status.
#[derive(Debug, Clone, Copy)]
pub struct OutputContext {
    pub json: bool,
    pub plain: bool,
    pub color: bool,
    pub quiet: bool,
    pub is_tty: bool,
    pub term_width: usize,
    pub units: UnitSystem,
}

impl OutputContext {
    /// Resolves output capabilities from flags and environment.
    #[must_use]
    pub fn resolve(
        json: bool,
        plain: bool,
        color_choice: ColorChoice,
        quiet: bool,
        units: UnitSystem,
    ) -> Self {
        let is_tty = std::io::stdout().is_terminal();
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let force_color = std::env::var_os("FORCE_COLOR").is_some_and(|v| !v.is_empty());

        let color = if json || plain || no_color {
            false
        } else {
            match color_choice {
                ColorChoice::Always => true,
                ColorChoice::Never => false,
                ColorChoice::Auto => is_tty || force_color,
            }
        };

        let term_width = std::env::var("COLUMNS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|&w| w >= 40)
            .unwrap_or(100);

        Self {
            json,
            plain: plain || !is_tty,
            color,
            quiet,
            is_tty,
            term_width,
            units,
        }
    }

    /// Prints an error in `--json` or structured human format (`§12.6`) and returns exit code.
    pub fn print_error(
        &self,
        code: ErrorCode,
        message: &str,
        cause: Option<&str>,
        hint: Option<&str>,
    ) -> u8 {
        if self.json {
            let payload = serde_json::json!({
                "ok": false,
                "error": ErrorPayload {
                    code,
                    message: message.to_owned(),
                    hint: hint.map(str::to_owned),
                }
            });
            println!(
                "{}",
                serde_json::to_string(&payload).unwrap_or_else(|_| "{\"ok\":false}".to_owned())
            );
        } else {
            let prefix = if self.color {
                "\x1b[1;31merror:\x1b[0m"
            } else {
                "error:"
            };
            eprintln!("{prefix} {message}");
            if let Some(c) = cause {
                eprintln!("  └ cause: {c}");
            }
            if let Some(h) = hint {
                let h_prefix = if self.color {
                    "\x1b[33mhint:\x1b[0m"
                } else {
                    "hint:"
                };
                eprintln!("{h_prefix} {h}");
            }
        }
        code.exit_code()
    }

    /// Prints `bark add` results (`Appendix D`).
    pub fn print_add_results(&self, results: &[(String, AddOutcome)]) {
        if self.json {
            let items: Vec<serde_json::Value> = results
                .iter()
                .map(|(src, out)| {
                    serde_json::json!({
                        "source": src,
                        "id": out.id,
                        "info_hash": out.info_hash,
                        "name": out.name,
                        "duplicate": out.duplicate,
                    })
                })
                .collect();
            println!("{}", serde_json::json!({ "ok": true, "results": items }));
            return;
        }
        if self.quiet {
            for (_, out) in results {
                println!("{}", out.id);
            }
            return;
        }
        for (_, out) in results {
            let mark = if self.plain { "+" } else { "✔" };
            if out.duplicate {
                println!(
                    "{mark} Duplicate \"{}\" (id {}, {})",
                    out.name, out.id, out.info_hash
                );
            } else {
                println!("{mark} Added \"{}\" (id {})", out.name, out.id);
            }
        }
    }

    /// Prints `bark list` output (`§12.4`, `Appendix D`).
    pub fn print_list(&self, torrents: &[TorrentSummary]) {
        if self.json {
            println!(
                "{}",
                serde_json::json!({ "ok": true, "torrents": torrents })
            );
            return;
        }

        if torrents.is_empty() {
            if !self.quiet {
                println!("No torrents.");
            }
            return;
        }

        // Fixed columns take ~56 chars; give remaining width to Name with middle ellipsis (§12.4).
        let name_width = self.term_width.saturating_sub(58).clamp(16, 44);
        let sep = if self.plain { "  " } else { " │ " };

        println!(
            "{:>4}{sep}{:<name_width$}{sep}{:<12}{sep}{:>6}{sep}{:>10}{sep}{:>10}{sep}{:>7}",
            "ID", "NAME", "STATE", "PROG", "DOWN", "UP", "ETA"
        );

        for t in torrents {
            let state_text = if self.plain {
                t.state.label().to_owned()
            } else {
                format!("{} {}", t.state.symbol(), t.state.label())
            };
            let name_fit = middle_ellipsis(&t.name, name_width);
            let pct = format!("{:.0}%", t.progress * 100.0);
            let down = format_rate(t.down_rate, self.units);
            let up = format_rate(t.up_rate, self.units);
            let eta = if t.state == bark_proto::TorrentState::Seeding
                || t.state == bark_proto::TorrentState::Completed
            {
                "-".to_owned()
            } else {
                format_eta(t.eta)
            };

            println!(
                "{:>4}{sep}{:<name_width$}{sep}{:<12}{sep}{:>6}{sep}{:>10}{sep}{:>10}{sep}{:>7}",
                t.id, name_fit, state_text, pct, down, up, eta
            );
        }
    }

    /// Prints `bark info` output (`Appendix D`).
    pub fn print_details(
        &self,
        d: &TorrentDetails,
        show_files: bool,
        show_peers: bool,
        show_trackers: bool,
    ) {
        if self.json {
            println!("{}", serde_json::to_string(d).unwrap_or_default());
            return;
        }

        println!("ID:         {}", d.id);
        println!("Name:       {}", d.name);
        println!("Hash:       {}", d.info_hash);
        println!(
            "State:      {} ({:.1}%)",
            d.state.label(),
            d.progress * 100.0
        );
        println!(
            "Size:       {} (downloaded {}, uploaded {}, ratio {:.2})",
            format_bytes(d.size, self.units),
            format_bytes(d.downloaded, self.units),
            format_bytes(d.uploaded, self.units),
            d.ratio
        );
        println!(
            "Speed:      down {}, up {}, ETA {}",
            format_rate(d.down_rate, self.units),
            format_rate(d.up_rate, self.units),
            format_eta(d.eta)
        );
        println!("Save path:  {}", d.save_path.display());
        if !d.labels.is_empty() {
            println!("Labels:     {}", d.labels.join(", "));
        }
        if let Some(err) = &d.error {
            println!("Error:      {err}");
        }

        if show_files {
            println!("\nFiles ({}):", d.files.len());
            for f in &d.files {
                println!(
                    "  [{}] {} ({}, {:.0}%, {:?})",
                    f.index,
                    f.path,
                    format_bytes(f.size, self.units),
                    f.progress * 100.0,
                    f.priority
                );
            }
        }
        if show_peers {
            println!("\nPeers ({}):", d.peers.len());
            for p in &d.peers {
                println!(
                    "  {}  {:.0}%  down {}  up {}  ({})",
                    p.addr,
                    p.progress * 100.0,
                    format_rate(p.down_rate, self.units),
                    format_rate(p.up_rate, self.units),
                    p.source
                );
            }
        }
        if show_trackers {
            println!("\nTrackers ({}):", d.trackers.len());
            for tr in &d.trackers {
                println!("  [{}] {} ({})", tr.tier, tr.url, tr.status);
            }
        }
    }

    /// Prints `bark stats` (`Appendix D`).
    pub fn print_stats(&self, s: &SessionStats) {
        if self.json {
            println!("{}", serde_json::json!({ "ok": true, "stats": s }));
            return;
        }
        println!(
            "Down: {}  Up: {}  Peers: {}  DHT nodes: {}",
            format_rate(s.down_rate, self.units),
            format_rate(s.up_rate, self.units),
            s.peers,
            s.dht_nodes
        );
        println!(
            "Torrents: {} active ({} downloading, {} seeding, {} paused, {} queued)",
            s.active, s.downloading, s.seeding, s.paused, s.queued
        );
        println!(
            "Alt speed: {}  Schedule: {}  Uptime: {}s",
            if s.alt_speed { "on" } else { "off" },
            s.schedule_mode,
            s.uptime
        );
    }

    /// Prints bulk action output (`pause`, `resume`, `remove`, `recheck`, `Appendix D`).
    pub fn print_bulk_result(&self, action: &str, res: &BulkActionResult) -> u8 {
        if self.json {
            println!("{}", serde_json::to_string(res).unwrap_or_default());
        } else if !self.quiet {
            if !res.succeeded.is_empty() {
                let ids: Vec<String> = res.succeeded.iter().map(ToString::to_string).collect();
                println!("{action}: {}", ids.join(", "));
            }
            for f in &res.failed {
                eprintln!("failed id {}: {} ({})", f.id, f.message, f.code.as_str());
            }
        }

        if res.ok {
            0
        } else if !res.succeeded.is_empty() {
            11 // §12.5 partial success
        } else if let Some(first) = res.failed.first() {
            first.code.exit_code()
        } else {
            1
        }
    }

    /// Prints `bark daemon status`.
    pub fn print_daemon_status(&self, st: &DaemonStatus) {
        if self.json {
            println!("{}", serde_json::json!({ "ok": true, "daemon": st }));
            return;
        }
        println!("Status:       running (pid {})", st.pid);
        println!("Version:      {}", st.version);
        println!("Uptime:       {}s", st.uptime_secs);
        println!("Socket:       {}", st.socket_path.display());
        println!("Data dir:     {}", st.data_dir.display());
        println!("Download dir: {}", st.download_dir.display());
        println!("Torrents:     {}", st.torrent_count);
        println!(
            "Listen port:  {}",
            st.listen_port
                .map_or_else(|| "none".to_owned(), |p| p.to_string())
        );
        if let Some(url) = &st.webui_url {
            println!("Web UI:       {url}");
        }
        println!(
            "Capabilities: utp={} pex={} lsd={} proxy={} bind={} ipfilter={} mse={} v2={}",
            st.capabilities.utp,
            st.capabilities.pex,
            st.capabilities.lsd,
            st.capabilities.proxy_peers,
            st.capabilities.interface_bind,
            st.capabilities.ip_filter,
            st.capabilities.mse_encryption,
            st.capabilities.bittorrent_v2
        );
    }

    /// Prints current bandwidth limits.
    pub fn print_limits(
        &self,
        down: Option<u64>,
        up: Option<u64>,
        alt_down: Option<u64>,
        alt_up: Option<u64>,
        alt_on: bool,
    ) {
        if self.json {
            println!(
                "{}",
                serde_json::json!({
                    "ok": true,
                    "limits": {
                        "download_bps": down,
                        "upload_bps": up,
                        "alt_download_bps": alt_down,
                        "alt_upload_bps": alt_up,
                        "alt_speed": alt_on
                    }
                })
            );
            return;
        }
        println!(
            "Global limits: down {}, up {}",
            format_rate_limit(down, self.units),
            format_rate_limit(up, self.units)
        );
        println!(
            "Alt limits:    down {}, up {} ({})",
            format_rate_limit(alt_down, self.units),
            format_rate_limit(alt_up, self.units),
            if alt_on { "active" } else { "inactive" }
        );
    }
}

/// Truncates `text` to at most `max_chars` using a middle ellipsis (`Ubuntu-24…amd64.iso`, `§12.4`).
#[must_use]
pub fn middle_ellipsis(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 4 {
        return text.to_owned();
    }
    let left_len = (max_chars - 1) / 2;
    let right_len = max_chars - 1 - left_len;
    let left: String = chars[..left_len].iter().collect();
    let right: String = chars[chars.len() - right_len..].iter().collect();
    format!("{left}…{right}")
}

/// Prompts for confirmation in interactive TTY mode (`§12.7`).
///
/// Returns `Ok(true)` if `--yes` is set or user enters `y`/`yes`.
/// Returns `Ok(false)` if non-TTY without `--yes`, or user declines (exit code 10).
pub fn confirm_destructive(prompt: &str, yes_flag: bool) -> bool {
    if yes_flag {
        return true;
    }
    if !std::io::stdin().is_terminal() {
        return false;
    }
    eprint!("{prompt} [y/N] ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    if std::io::stdin().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_ellipsis_preserves_prefix_and_suffix() {
        let short = middle_ellipsis("ubuntu.iso", 20);
        assert_eq!(short, "ubuntu.iso");

        let long = middle_ellipsis("Ubuntu-24.04.1-desktop-amd64.iso", 18);
        assert_eq!(long.chars().count(), 18);
        assert!(long.starts_with("Ubuntu-2"));
        assert!(long.ends_with("amd64.iso"));
        assert!(long.contains('…'));
    }
}
