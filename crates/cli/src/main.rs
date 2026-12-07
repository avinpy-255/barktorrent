//! Command-line and interactive TUI entry point for Bark Torrent (`bark`).

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use bark_core::DEFAULT_ENGINE_NAME;
use bark_proto::VersionOutput;
use clap::{Parser, Subcommand, ValueEnum};

/// Colour output preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum ColorChoice {
    Auto,
    Always,
    Never,
}

/// Bark Torrent — lightweight, free, open-source BitTorrent client.
#[derive(Debug, Parser)]
#[command(
    name = "bark",
    about = "Lightweight, free, open-source BitTorrent client",
    disable_version_flag = true
)]
struct Cli {
    /// Emit machine-readable JSON on stdout.
    #[arg(long, global = true)]
    json: bool,

    /// Disable colour, progress bars, and Unicode box drawing.
    #[arg(long, global = true)]
    plain: bool,

    /// Override terminal colour detection.
    #[arg(long, value_enum, default_value_t = ColorChoice::Auto, global = true)]
    color: ColorChoice,

    /// Decrease output verbosity.
    #[arg(short, long, global = true)]
    quiet: bool,

    /// Increase output verbosity (repeatable).
    #[arg(short, long, action = clap::ArgAction::Count, global = true)]
    verbose: u8,

    /// Use an alternate config file path.
    #[arg(long, value_name = "PATH", global = true)]
    config: Option<PathBuf>,

    /// Connect to a specific daemon socket path.
    #[arg(long, value_name = "PATH", global = true)]
    socket: Option<PathBuf>,

    /// Fail instead of auto-starting the background daemon.
    #[arg(long, global = true)]
    no_autostart: bool,

    /// Run an in-process session instead of connecting to the daemon.
    #[arg(long, global = true)]
    embedded: bool,

    /// Show the large ASCII dog splash screen on startup.
    #[arg(long)]
    splash: bool,

    /// Print version information.
    #[arg(short = 'V', long = "version", global = true)]
    version: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Background daemon management.
    Daemon {
        #[command(subcommand)]
        action: DaemonAction,
    },
}

#[derive(Debug, Subcommand)]
enum DaemonAction {
    /// Show daemon status.
    Status,
}

fn format_version_text() -> String {
    format!("bark {}", env!("CARGO_PKG_VERSION"))
}

fn build_version_json() -> VersionOutput {
    VersionOutput {
        ok: true,
        name: "bark".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        engine: DEFAULT_ENGINE_NAME.to_owned(),
        features: bark_daemon::enabled_features()
            .into_iter()
            .map(str::to_owned)
            .collect(),
    }
}

fn run(cli: Cli) -> u8 {
    if cli.version {
        if cli.json {
            let payload = build_version_json();
            println!(
                "{}",
                serde_json::to_string(&payload).expect("VersionOutput serialization cannot fail")
            );
        } else {
            println!("{}", format_version_text());
        }
        return 0;
    }

    match cli.command {
        Some(Command::Daemon {
            action: DaemonAction::Status,
        }) => {
            if cli.json {
                println!(
                    "{{\"ok\":false,\"error\":{{\"code\":\"daemon-unavailable\",\"message\":\"daemon is not implemented yet (M1)\"}}}}"
                );
            } else {
                eprintln!("error: daemon status is not available yet (planned for M1)");
            }
            5
        }
        None => {
            if cli.json {
                println!("{{\"ok\":true,\"message\":\"Bark Torrent CLI skeleton ready (M0)\"}}");
            } else {
                println!(
                    "Bark Torrent {} — interactive TUI and daemon arrive in M1/M2. Run `bark --help` or `bark --version`.",
                    env!("CARGO_PKG_VERSION")
                );
            }
            0
        }
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    ExitCode::from(run(cli))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_version_with_json() {
        let cli = Cli::try_parse_from(["bark", "--version", "--json"]).unwrap();
        assert!(cli.version);
        assert!(cli.json);
    }

    #[test]
    fn version_json_contains_ok_and_engine() {
        let v = build_version_json();
        assert!(v.ok);
        assert_eq!(v.name, "bark");
        assert_eq!(v.engine, "librqbit");
        assert!(v.features.contains(&"webui".to_owned()));
    }
}
