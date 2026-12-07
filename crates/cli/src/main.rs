//! Command-line and interactive TUI entry point for Bark Torrent (`bark`).

// SEC-13: unsafe is forbidden everywhere except the dedicated Windows detached-process module.
#![cfg_attr(not(windows), forbid(unsafe_code))]
#![cfg_attr(windows, deny(unsafe_code))]

mod client;
mod commands;
mod output;
#[cfg(windows)]
mod win_spawn;

use std::io::Read;
use std::path::Path;
use std::process::ExitCode;
use std::time::Duration;

use bark_core::config::{set_config_key, unset_config_key};
use bark_core::{parse_rate, shorten_home, AppPaths, Config, CoreError, DEFAULT_ENGINE_NAME};
use bark_daemon::ipc::IpcClient;
use bark_daemon::service::{install_service, uninstall_service};
use bark_proto::{
    AddOptionsDto, ErrorCode, FileChange, FilePriority, ListQuery, QueueMove, RateLimits,
    TorrentOptionsPatch, TorrentSourceDto, TorrentState, VersionOutput,
};
use base64::Engine as _;
use clap::{CommandFactory, Parser};
use indicatif::{MultiProgress, ProgressBar, ProgressStyle};
use tracing_subscriber::EnvFilter;

use crate::client::{
    parse_priority, spawn_detached_daemon, wait_for_daemon_ready, Backend, CliError,
};
use crate::commands::{
    parse_id_or_prefix, parse_index_list, parse_sort_spec, parse_state, select_args_to_dto,
    AddArgs, Cli, Command, ConfigAction, DaemonAction, LabelAction, QueueDirArg, TrackerAction,
};
use crate::output::{confirm_destructive, OutputContext};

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

fn init_logging(
    verbose: u8,
    quiet: bool,
    is_daemon_run: bool,
    log_file: Option<&Path>,
    cfg: &Config,
) {
    let default_level = if quiet {
        "error"
    } else {
        match verbose {
            0 => {
                if is_daemon_run {
                    cfg.log.level.as_str()
                } else {
                    "warn"
                }
            }
            1 => "info",
            2 => "debug",
            _ => "trace",
        }
    };

    let filter =
        EnvFilter::try_from_env("BARK_LOG").unwrap_or_else(|_| EnvFilter::new(default_level));

    if let Some(path) = log_file {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = tracing_subscriber::fmt()
                .with_env_filter(filter)
                .with_ansi(false)
                .with_writer(std::sync::Mutex::new(file))
                .try_init();
            return;
        }
    }

    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let code = run(cli).await;
    ExitCode::from(code)
}

async fn run(cli: Cli) -> u8 {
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

    // Completions do not require config or daemon.
    if let Some(Command::Completions { shell }) = &cli.command {
        let mut cmd = Cli::command();
        clap_complete::generate(*shell, &mut cmd, "bark", &mut std::io::stdout());
        return 0;
    }

    let paths = match AppPaths::resolve(cli.config.as_deref(), cli.socket.as_deref()) {
        Ok(p) => p,
        Err(e) => {
            let out = OutputContext::resolve(
                cli.json,
                cli.plain,
                cli.color,
                cli.quiet,
                Default::default(),
            );
            return out.print_error(ErrorCode::Internal, &e.to_string(), None, None);
        }
    };

    let daemon_log_file = match &cli.command {
        Some(Command::Daemon {
            action: DaemonAction::Run { log_file },
        }) => Some(log_file.clone()),
        _ => None,
    };
    let is_daemon_run = daemon_log_file.is_some();

    // Load config (except `config validate` and `config path` which handle errors explicitly).
    let (config, cfg_warnings) = match Config::load(&paths.config_file) {
        Ok(loaded) => (loaded.config, loaded.warnings),
        Err(e) => {
            if matches!(
                cli.command,
                Some(Command::Config {
                    action: ConfigAction::Validate | ConfigAction::Path | ConfigAction::Edit
                })
            ) {
                (Config::default(), Vec::new())
            } else {
                let out = OutputContext::resolve(
                    cli.json,
                    cli.plain,
                    cli.color,
                    cli.quiet,
                    Default::default(),
                );
                return out.print_error(
                    ErrorCode::InvalidInput,
                    &e.to_string(),
                    None,
                    Some("Run `bark config validate` to inspect configuration errors."),
                );
            }
        }
    };

    init_logging(
        cli.verbose,
        cli.quiet,
        is_daemon_run,
        daemon_log_file.as_ref().and_then(|o| o.as_deref()),
        &config,
    );
    for w in &cfg_warnings {
        if !cli.json && !cli.quiet {
            eprintln!("warning: {w}");
        }
    }

    let out = OutputContext::resolve(
        cli.json,
        cli.plain,
        cli.color,
        cli.quiet,
        config.unit_system(),
    );

    if cli.splash && cli.command.is_none() {
        print_ascii_splash();
    }

    match dispatch(cli, paths, config, out).await {
        Ok(code) => code,
        Err(err) => {
            let default_code = out.print_error(
                err.code,
                &err.message,
                err.cause.as_deref(),
                err.hint.as_deref(),
            );
            err.exit_code.unwrap_or(default_code)
        }
    }
}

async fn dispatch(
    cli: Cli,
    paths: AppPaths,
    config: Config,
    out: OutputContext,
) -> Result<u8, CliError> {
    let Some(command) = cli.command else {
        // M1 default: print `bark list` and a hint (full interactive TUI arrives in M2).
        let mut backend = Backend::connect(
            &paths,
            &config,
            cli.embedded,
            cli.no_autostart,
            cli.config.as_deref(),
            cli.socket.as_deref(),
        )
        .await?;
        let torrents = backend.list(ListQuery::default()).await?;
        backend.finish().await;
        out.print_list(&torrents);
        if !out.json && !out.quiet {
            eprintln!(
                "hint: interactive TUI arrives in M2; use `bark --help` for scriptable commands"
            );
        }
        return Ok(0);
    };

    match command {
        Command::Config { action } => handle_config(action, &paths, out),
        Command::Daemon { action } => {
            handle_daemon(
                action,
                &paths,
                &config,
                out,
                cli.config.as_deref(),
                cli.socket.as_deref(),
            )
            .await
        }
        Command::Doctor { bundle, no_redact } => {
            handle_doctor(&paths, &config, out, bundle.as_deref(), no_redact).await
        }
        Command::Backup { file } => handle_backup(&paths, &file, out),
        Command::Restore { file, yes } => handle_restore(&paths, &file, yes, out),
        Command::Completions { .. } => unreachable!(),
        other => {
            let mut backend = Backend::connect(
                &paths,
                &config,
                cli.embedded,
                cli.no_autostart,
                cli.config.as_deref(),
                cli.socket.as_deref(),
            )
            .await?;
            let res = handle_session_command(other, &mut backend, &config, out).await;
            backend.finish().await;
            res
        }
    }
}

async fn handle_session_command(
    command: Command,
    backend: &mut Backend,
    config: &Config,
    out: OutputContext,
) -> Result<u8, CliError> {
    match command {
        Command::Add(args) => handle_add(args, backend, out).await,
        Command::List(args) => {
            let (sort, sort_dir) = parse_sort_spec(&args.sort).map_err(CliError::from_core)?;
            let state = args
                .state
                .as_deref()
                .map(parse_state)
                .transpose()
                .map_err(CliError::from_core)?;
            let query = ListQuery {
                state,
                label: args.label,
                filter: args.filter,
                sort,
                sort_dir,
            };
            if args.watch {
                loop {
                    let torrents = backend.list(query.clone()).await?;
                    if out.is_tty && !out.json && !out.plain {
                        print!("\x1b[2J\x1b[H");
                    }
                    out.print_list(&torrents);
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => return Ok(0),
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                    }
                }
            } else {
                let torrents = backend.list(query).await?;
                out.print_list(&torrents);
                Ok(0)
            }
        }
        Command::Info(args) => {
            let sel = parse_id_or_prefix(&args.id).map_err(CliError::from_core)?;
            let id = backend.resolve_one(sel).await?;
            let details = backend.get(id).await?;
            let any_flag = args.files || args.peers || args.trackers;
            let show_files = args.all || args.files || !any_flag;
            let show_peers = args.all || args.peers;
            let show_trackers = args.all || args.trackers;
            out.print_details(&details, show_files, show_peers, show_trackers);
            Ok(0)
        }
        Command::Pause(args) => {
            let sel = select_args_to_dto(&args).map_err(CliError::from_core)?;
            let res = backend.pause(sel).await?;
            Ok(out.print_bulk_result("Paused", &res))
        }
        Command::Resume(args) => {
            let sel = select_args_to_dto(&args.select).map_err(CliError::from_core)?;
            let res = backend.resume(sel, args.force).await?;
            Ok(out.print_bulk_result("Resumed", &res))
        }
        Command::Remove(args) => {
            let sel = select_args_to_dto(&args.select).map_err(CliError::from_core)?;
            if args.delete_files || args.select.all {
                let prompt = if args.delete_files {
                    "Remove selected torrent(s) and DELETE downloaded files?"
                } else {
                    "Remove ALL torrents from the session?"
                };
                if !confirm_destructive(prompt, args.yes) {
                    return Err(CliError::cancelled(
                        "operation cancelled (confirmation declined or non-interactive without --yes)",
                        Some("Pass `-y` / `--yes` to confirm destructive removal in scripts."),
                    ));
                }
            }
            let res = backend.remove(sel, args.delete_files).await?;
            Ok(out.print_bulk_result("Removed", &res))
        }
        Command::Recheck(args) => {
            let sel = select_args_to_dto(&args).map_err(CliError::from_core)?;
            let res = backend.recheck(sel).await?;
            Ok(out.print_bulk_result("Rechecked", &res))
        }
        Command::Move { id, dest } => {
            let sel = parse_id_or_prefix(&id).map_err(CliError::from_core)?;
            let tid = backend.resolve_one(sel).await?;
            backend.move_storage(tid, dest.clone()).await?;
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "id": tid, "save_path": dest })
                );
            } else if !out.quiet {
                println!("Moved torrent {tid} to {}", dest.display());
            }
            Ok(0)
        }
        Command::Rename { id, name } => {
            let sel = parse_id_or_prefix(&id).map_err(CliError::from_core)?;
            let tid = backend.resolve_one(sel).await?;
            backend
                .set_options(
                    tid,
                    TorrentOptionsPatch {
                        name: Some(name.clone()),
                        ..Default::default()
                    },
                )
                .await?;
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "id": tid, "name": name })
                );
            } else if !out.quiet {
                println!("Renamed torrent {tid} to \"{name}\"");
            }
            Ok(0)
        }
        Command::Files(args) => {
            let sel = parse_id_or_prefix(&args.id).map_err(CliError::from_core)?;
            let tid = backend.resolve_one(sel).await?;
            let mut changes = Vec::new();
            if let Some(ref sel_raw) = args.select {
                for idx in parse_index_list(sel_raw).map_err(CliError::from_core)? {
                    changes.push(FileChange {
                        index: idx,
                        priority: FilePriority::Normal,
                    });
                }
            }
            if let Some(ref desel_raw) = args.deselect {
                for idx in parse_index_list(desel_raw).map_err(CliError::from_core)? {
                    changes.push(FileChange {
                        index: idx,
                        priority: FilePriority::Skip,
                    });
                }
            }
            for spec in &args.priorities {
                let (prio_s, idx_s) = spec.split_once(':').ok_or_else(|| {
                    CliError::simple(
                        ErrorCode::InvalidInput,
                        format!("invalid --priority \"{spec}\": expected <level>:<indices>"),
                        None,
                    )
                })?;
                let priority = parse_priority(prio_s).map_err(CliError::from_core)?;
                for idx in parse_index_list(idx_s).map_err(CliError::from_core)? {
                    changes.push(FileChange {
                        index: idx,
                        priority,
                    });
                }
            }

            if changes.is_empty() {
                let details = backend.get(tid).await?;
                out.print_details(&details, true, false, false);
            } else {
                backend.set_files(tid, changes).await?;
                if out.json {
                    println!("{}", serde_json::json!({ "ok": true, "id": tid }));
                } else if !out.quiet {
                    println!("Updated file selection for torrent {tid}");
                }
            }
            Ok(0)
        }
        Command::Queue { id, direction } => {
            let sel = parse_id_or_prefix(&id).map_err(CliError::from_core)?;
            let tid = backend.resolve_one(sel).await?;
            let mv = match direction {
                QueueDirArg::Up => QueueMove::Up,
                QueueDirArg::Down => QueueMove::Down,
                QueueDirArg::Top => QueueMove::Top,
                QueueDirArg::Bottom => QueueMove::Bottom,
            };
            backend.queue_move(tid, mv).await?;
            if out.json {
                println!("{}", serde_json::json!({ "ok": true, "id": tid }));
            } else if !out.quiet {
                println!("Updated queue position for torrent {tid}");
            }
            Ok(0)
        }
        Command::Label { id, action, label } => {
            let sel = parse_id_or_prefix(&id).map_err(CliError::from_core)?;
            let tid = backend.resolve_one(sel).await?;
            let patch = match action {
                LabelAction::Add => TorrentOptionsPatch {
                    add_labels: vec![label.clone()],
                    ..Default::default()
                },
                LabelAction::Rm => TorrentOptionsPatch {
                    remove_labels: vec![label.clone()],
                    ..Default::default()
                },
            };
            backend.set_options(tid, patch).await?;
            if out.json {
                println!("{}", serde_json::json!({ "ok": true, "id": tid }));
            } else if !out.quiet {
                println!("Updated label \"{label}\" on torrent {tid}");
            }
            Ok(0)
        }
        Command::Trackers { id, action, url } => {
            let sel = parse_id_or_prefix(&id).map_err(CliError::from_core)?;
            let tid = backend.resolve_one(sel).await?;
            match (action, url) {
                (None, _) => {
                    let details = backend.get(tid).await?;
                    if out.json {
                        println!(
                            "{}",
                            serde_json::json!({ "ok": true, "trackers": details.trackers })
                        );
                    } else {
                        out.print_details(&details, false, false, true);
                    }
                    Ok(0)
                }
                (Some(TrackerAction::Add), Some(u)) => {
                    backend
                        .trackers_edit(tid, Some(vec![u.clone()]), None)
                        .await?;
                    if out.json {
                        println!(
                            "{}",
                            serde_json::json!({ "ok": true, "id": tid, "added": u })
                        );
                    } else if !out.quiet {
                        println!("Added tracker {u} to torrent {tid}");
                    }
                    Ok(0)
                }
                (Some(TrackerAction::Rm), Some(u)) => {
                    backend
                        .trackers_edit(tid, None, Some(vec![u.clone()]))
                        .await?;
                    if out.json {
                        println!(
                            "{}",
                            serde_json::json!({ "ok": true, "id": tid, "removed": u })
                        );
                    } else if !out.quiet {
                        println!("Removed tracker {u} from torrent {tid}");
                    }
                    Ok(0)
                }
                (Some(_), None) => Err(CliError::simple(
                    ErrorCode::InvalidInput,
                    "tracker URL is required for add/rm",
                    None,
                )),
            }
        }
        Command::Limit(args) => {
            if args.alt_on {
                backend.set_alt_speed(true).await?;
                if out.json {
                    println!("{}", serde_json::json!({ "ok": true, "alt_speed": true }));
                } else if !out.quiet {
                    println!("Alt speed enabled");
                }
                return Ok(0);
            }
            if args.alt_off {
                backend.set_alt_speed(false).await?;
                if out.json {
                    println!("{}", serde_json::json!({ "ok": true, "alt_speed": false }));
                } else if !out.quiet {
                    println!("Alt speed disabled");
                }
                return Ok(0);
            }

            if args.direction.is_none() {
                let dl = parse_rate(&config.limits.download).unwrap_or(None);
                let ul = parse_rate(&config.limits.upload).unwrap_or(None);
                let adl = parse_rate(&config.limits.alt_download).unwrap_or(None);
                let aul = parse_rate(&config.limits.alt_upload).unwrap_or(None);
                let st = backend.stats().await?;
                out.print_limits(dl, ul, adl, aul, st.alt_speed);
                return Ok(0);
            }

            let dir = args.direction.as_deref().unwrap_or("");
            let rate_raw = args.rate.as_deref().ok_or_else(|| {
                CliError::simple(
                    ErrorCode::InvalidInput,
                    "missing rate value (e.g. `bark limit down 5M`)",
                    None,
                )
            })?;
            let bps = parse_rate(rate_raw).map_err(CliError::from_core)?;

            if let Some(ref tid_raw) = args.torrent {
                let sel = parse_id_or_prefix(tid_raw).map_err(CliError::from_core)?;
                let tid = backend.resolve_one(sel).await?;
                let mut limits = RateLimits::default();
                match dir.to_ascii_lowercase().as_str() {
                    "down" | "dl" => limits.download_bps = bps,
                    "up" | "ul" => limits.upload_bps = bps,
                    _ => {
                        return Err(CliError::simple(
                            ErrorCode::InvalidInput,
                            format!("unknown direction \"{dir}\": expected down or up"),
                            None,
                        ));
                    }
                }
                backend
                    .set_options(
                        tid,
                        TorrentOptionsPatch {
                            limits: Some(limits),
                            ..Default::default()
                        },
                    )
                    .await?;
            } else {
                let mut limits = RateLimits {
                    download_bps: parse_rate(&config.limits.download).unwrap_or(None),
                    upload_bps: parse_rate(&config.limits.upload).unwrap_or(None),
                };
                match dir.to_ascii_lowercase().as_str() {
                    "down" | "dl" => limits.download_bps = bps,
                    "up" | "ul" => limits.upload_bps = bps,
                    _ => {
                        return Err(CliError::simple(
                            ErrorCode::InvalidInput,
                            format!("unknown direction \"{dir}\": expected down or up"),
                            None,
                        ));
                    }
                }
                backend.set_global_limits(limits).await?;
            }

            if out.json {
                println!("{}", serde_json::json!({ "ok": true }));
            } else if !out.quiet {
                println!("Updated {dir} limit to {rate_raw}");
            }
            Ok(0)
        }
        Command::Stats { watch } => {
            if watch {
                loop {
                    let s = backend.stats().await?;
                    if out.is_tty && !out.json && !out.plain {
                        print!("\x1b[2J\x1b[H");
                    }
                    out.print_stats(&s);
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => return Ok(0),
                        _ = tokio::time::sleep(Duration::from_secs(1)) => {}
                    }
                }
            } else {
                let s = backend.stats().await?;
                out.print_stats(&s);
                Ok(0)
            }
        }
        _ => unreachable!(),
    }
}

async fn handle_add(
    args: AddArgs,
    backend: &mut Backend,
    out: OutputContext,
) -> Result<u8, CliError> {
    let selected_files = args
        .files
        .as_deref()
        .map(parse_index_list)
        .transpose()
        .map_err(CliError::from_core)?;

    let down_lim = args
        .limit_down
        .as_deref()
        .map(parse_rate)
        .transpose()
        .map_err(CliError::from_core)?
        .flatten();
    let up_lim = args
        .limit_up
        .as_deref()
        .map(parse_rate)
        .transpose()
        .map_err(CliError::from_core)?
        .flatten();
    let limits = if down_lim.is_some() || up_lim.is_some() {
        Some(RateLimits {
            download_bps: down_lim,
            upload_bps: up_lim,
        })
    } else {
        None
    };

    let mut outcomes = Vec::new();
    for raw in &args.sources {
        let source = parse_torrent_source(raw)?;
        let opts = AddOptionsDto {
            save_path: args.save_path.clone(),
            paused: args.paused,
            selected_files: selected_files.clone(),
            sequential: args.sequential,
            labels: args.labels.clone(),
            category: args.category.clone(),
            limits,
            skip_check: args.skip_check,
            fail_on_duplicate: args.fail_on_duplicate,
        };
        let added = backend.add(source, opts).await?;
        outcomes.push((raw.clone(), added));
    }

    if args.wait && !outcomes.is_empty() {
        let ids: Vec<u32> = outcomes.iter().map(|(_, o)| o.id).collect();
        wait_for_torrents(backend, &ids, out).await?;
    }

    out.print_add_results(&outcomes);
    Ok(0)
}

async fn wait_for_torrents(
    backend: &mut Backend,
    ids: &[u32],
    out: OutputContext,
) -> Result<(), CliError> {
    let mp = MultiProgress::new();
    let use_bars = out.is_tty && !out.json && !out.plain;
    let mut bars: std::collections::HashMap<u32, ProgressBar> = std::collections::HashMap::new();
    let mut last_pct_step: std::collections::HashMap<u32, u8> = std::collections::HashMap::new();

    if use_bars {
        let style =
            ProgressStyle::with_template("{prefix:.bold} [{bar:28.cyan/blue}] {percent:>3}% {msg}")
                .unwrap_or_else(|_| ProgressStyle::default_bar())
                .progress_chars("█░-");
        for &id in ids {
            let pb = mp.add(ProgressBar::new(1000));
            pb.set_style(style.clone());
            pb.set_prefix(format!("#{id}"));
            bars.insert(id, pb);
        }
    }

    loop {
        let list = backend.list(ListQuery::default()).await?;
        let mut all_done = true;

        for &id in ids {
            let Some(t) = list.iter().find(|x| x.id == id) else {
                continue;
            };
            if t.state == TorrentState::Error {
                return Err(CliError::simple(
                    ErrorCode::Io,
                    format!(
                        "torrent {id} entered error state: {}",
                        t.error.as_deref().unwrap_or("unknown error")
                    ),
                    None,
                ));
            }
            let done = t.progress >= 1.0
                || matches!(t.state, TorrentState::Seeding | TorrentState::Completed);
            if !done {
                all_done = false;
            }

            if use_bars {
                if let Some(pb) = bars.get(&id) {
                    pb.set_position((t.progress * 1000.0).round() as u64);
                    pb.set_message(format!(
                        "{} ({})",
                        t.name,
                        bark_core::format_rate(t.down_rate, out.units)
                    ));
                    if done {
                        pb.finish();
                    }
                }
            } else if !out.json && !out.quiet {
                let pct = ((t.progress * 100.0).floor() as u8 / 10) * 10;
                let prev = last_pct_step.get(&id).copied().unwrap_or(0);
                if pct > prev || done {
                    let final_pct = if done { 100 } else { pct };
                    last_pct_step.insert(id, final_pct);
                    eprintln!("torrent #{id} ({}): {final_pct}%", t.name);
                }
            }
        }

        if all_done {
            return Ok(());
        }

        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                // Exit code 10 on Ctrl+C during --wait (§12.5).
                return Err(CliError::cancelled(
                    "interrupted while waiting for torrent completion",
                    None,
                ));
            }
            _ = tokio::time::sleep(Duration::from_millis(250)) => {}
        }
    }
}

fn parse_torrent_source(raw: &str) -> Result<TorrentSourceDto, CliError> {
    if raw == "-" {
        let mut buf = Vec::new();
        std::io::stdin().read_to_end(&mut buf).map_err(|e| {
            CliError::simple(ErrorCode::Io, format!("failed to read stdin: {e}"), None)
        })?;
        bark_core::validate_torrent_bytes_len(buf.len()).map_err(CliError::from_core)?;
        return Ok(TorrentSourceDto::BytesBase64(
            base64::engine::general_purpose::STANDARD.encode(&buf),
        ));
    }
    if raw.starts_with("magnet:") {
        return Ok(TorrentSourceDto::Magnet(raw.to_owned()));
    }
    if raw.starts_with("http://") || raw.starts_with("https://") {
        let _ = url::Url::parse(raw).map_err(|e| {
            CliError::simple(
                ErrorCode::InvalidInput,
                format!("invalid URL \"{raw}\": {e}"),
                None,
            )
        })?;
        return Ok(TorrentSourceDto::Url(raw.to_owned()));
    }
    let path = std::path::PathBuf::from(raw);
    if !path.exists() {
        return Err(CliError::simple(
            ErrorCode::InvalidInput,
            format!("torrent file or magnet not found: \"{raw}\""),
            Some("Pass a magnet URI, HTTP(S) URL, existing `.torrent` file, or `-` for stdin."),
        ));
    }
    Ok(TorrentSourceDto::File(path))
}

fn handle_config(
    action: ConfigAction,
    paths: &AppPaths,
    out: OutputContext,
) -> Result<u8, CliError> {
    match action {
        ConfigAction::Path => {
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "path": paths.config_file })
                );
            } else {
                println!("{}", paths.config_file.display());
            }
            Ok(0)
        }
        ConfigAction::Get { key } => {
            let loaded = Config::load(&paths.config_file).map_err(CliError::from_core)?;
            let val = loaded
                .config
                .get_key_json(&key)
                .map_err(CliError::from_core)?;
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "key": key, "value": val })
                );
            } else {
                println!("{val}");
            }
            Ok(0)
        }
        ConfigAction::Set { key, value } => {
            let outcome =
                set_config_key(&paths.config_file, &key, &value).map_err(CliError::from_core)?;
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "key": outcome.key,
                        "restart_required": outcome.restart_required
                    })
                );
            } else {
                println!("Set {}", outcome.key);
                if outcome.restart_required {
                    eprintln!("restart-required: run `bark daemon restart` for this change to take effect");
                }
            }
            Ok(0)
        }
        ConfigAction::Unset { key } => {
            let outcome =
                unset_config_key(&paths.config_file, &key).map_err(CliError::from_core)?;
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "key": outcome.key,
                        "restart_required": outcome.restart_required
                    })
                );
            } else {
                println!("Reset {} to default", outcome.key);
            }
            Ok(0)
        }
        ConfigAction::List => {
            let loaded = Config::load(&paths.config_file).map_err(CliError::from_core)?;
            let redacted = loaded.config.redacted();
            if out.json {
                println!("{}", serde_json::json!({ "ok": true, "config": redacted }));
            } else {
                let toml_s = toml::to_string_pretty(&redacted)
                    .map_err(|e| CliError::simple(ErrorCode::Internal, e.to_string(), None))?;
                print!("{toml_s}");
            }
            Ok(0)
        }
        ConfigAction::Edit => {
            if !paths.config_file.exists() {
                Config::default()
                    .save_atomic(&paths.config_file)
                    .map_err(CliError::from_core)?;
            }
            let editor = std::env::var("VISUAL")
                .or_else(|_| std::env::var("EDITOR"))
                .unwrap_or_else(|_| "vi".to_owned());
            let status = std::process::Command::new(&editor)
                .arg(&paths.config_file)
                .status()
                .map_err(|e| {
                    CliError::simple(
                        ErrorCode::Io,
                        format!("failed to launch editor \"{editor}\": {e}"),
                        None,
                    )
                })?;
            Ok(if status.success() { 0 } else { 1 })
        }
        ConfigAction::Validate => {
            let loaded = Config::load(&paths.config_file).map_err(CliError::from_core)?;
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "path": paths.config_file,
                        "warnings": loaded.warnings
                    })
                );
            } else {
                println!("Config is valid: {}", paths.config_file.display());
                for w in &loaded.warnings {
                    eprintln!("warning: {w}");
                }
            }
            Ok(0)
        }
    }
}

async fn handle_daemon(
    action: DaemonAction,
    paths: &AppPaths,
    config: &Config,
    out: OutputContext,
    config_override: Option<&Path>,
    socket_override: Option<&Path>,
) -> Result<u8, CliError> {
    match action {
        DaemonAction::Run { .. } => {
            bark_daemon::run_daemon(paths.clone(), config.clone())
                .await
                .map_err(CliError::from_core)?;
            Ok(0)
        }
        DaemonAction::Start => {
            if IpcClient::connect(&paths.socket_path, "bark-cli")
                .await
                .is_ok()
            {
                if out.json {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": true, "already_running": true })
                    );
                } else if !out.quiet {
                    println!("Daemon is already running");
                }
                return Ok(0);
            }
            spawn_detached_daemon(paths, config_override, socket_override)?;
            wait_for_daemon_ready(&paths.socket_path, Duration::from_secs(10)).await?;
            if out.json {
                println!("{}", serde_json::json!({ "ok": true, "started": true }));
            } else if !out.quiet {
                println!("Daemon started ({})", paths.socket_path.display());
            }
            Ok(0)
        }
        DaemonAction::Stop => {
            let mut client = IpcClient::connect(&paths.socket_path, "bark-cli")
                .await
                .map_err(CliError::from_ipc)?;
            client.daemon_shutdown().await.map_err(CliError::from_ipc)?;
            if out.json {
                println!("{}", serde_json::json!({ "ok": true, "stopped": true }));
            } else if !out.quiet {
                println!("Daemon stopped");
            }
            Ok(0)
        }
        DaemonAction::Restart => {
            if let Ok(mut client) = IpcClient::connect(&paths.socket_path, "bark-cli").await {
                let _ = client.daemon_shutdown().await;
                let stop_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
                while tokio::time::Instant::now() < stop_deadline {
                    if IpcClient::connect(&paths.socket_path, "bark-cli")
                        .await
                        .is_err()
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
            spawn_detached_daemon(paths, config_override, socket_override)?;
            wait_for_daemon_ready(&paths.socket_path, Duration::from_secs(10)).await?;
            if out.json {
                println!("{}", serde_json::json!({ "ok": true, "restarted": true }));
            } else if !out.quiet {
                println!("Daemon restarted");
            }
            Ok(0)
        }
        DaemonAction::Status => {
            let mut client = IpcClient::connect(&paths.socket_path, "bark-cli")
                .await
                .map_err(CliError::from_ipc)?;
            let st = client.daemon_status().await.map_err(CliError::from_ipc)?;
            out.print_daemon_status(&st);
            Ok(0)
        }
        DaemonAction::Install => {
            let exe = std::env::current_exe()
                .map_err(|e| CliError::simple(ErrorCode::Internal, e.to_string(), None))?;
            let res = install_service(&exe).map_err(CliError::from_core)?;
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({ "ok": true, "service_file": res.service_file, "message": res.message })
                );
            } else {
                println!("{} ({})", res.message, res.service_file.display());
            }
            Ok(0)
        }
        DaemonAction::Uninstall { purge, yes } => {
            let removed = uninstall_service().map_err(CliError::from_core)?;
            if purge {
                let prompt = format!(
                    "Delete ALL Bark config, database, logs, and cache under {} / {}?",
                    paths.data_dir.display(),
                    paths.config_file.display()
                );
                if !confirm_destructive(&prompt, yes) {
                    return Err(CliError::cancelled(
                        "purge cancelled",
                        Some("Pass `-y` to confirm purging Bark data."),
                    ));
                }
                for dir in [&paths.data_dir, &paths.log_dir, &paths.cache_dir] {
                    if dir.exists() {
                        let _ = std::fs::remove_dir_all(dir);
                    }
                }
                if paths.config_file.exists() {
                    let _ = std::fs::remove_file(&paths.config_file);
                }
            }
            if out.json {
                println!(
                    "{}",
                    serde_json::json!({
                        "ok": true,
                        "removed_service": removed.as_ref().map(|r| &r.service_file),
                        "purged": purge
                    })
                );
            } else {
                match removed {
                    Some(r) => println!("{}", r.message),
                    None => println!("No installed daemon service found"),
                }
                if purge {
                    println!("Purged Bark config, state, logs, and cache");
                }
            }
            Ok(0)
        }
        DaemonAction::Logs { lines } => {
            let log_path = paths.log_dir.join("daemon.log");
            if !log_path.exists() {
                if !out.quiet {
                    println!("No daemon log at {}", log_path.display());
                }
                return Ok(0);
            }
            let content = std::fs::read_to_string(&log_path)
                .map_err(|e| CliError::from_core(CoreError::Io(e)))?;
            let all_lines: Vec<&str> = content.lines().collect();
            let start = all_lines.len().saturating_sub(lines);
            for line in &all_lines[start..] {
                println!("{line}");
            }
            Ok(0)
        }
    }
}

async fn handle_doctor(
    paths: &AppPaths,
    config: &Config,
    out: OutputContext,
    bundle_path: Option<&Path>,
    no_redact: bool,
) -> Result<u8, CliError> {
    let mut checks = Vec::new();
    let cfg_ok = Config::load(&paths.config_file);
    checks.push((
        "config",
        cfg_ok.is_ok(),
        match &cfg_ok {
            Ok(_) => format!("valid ({})", paths.config_file.display()),
            Err(e) => e.to_string(),
        },
    ));

    let dirs_ok = paths.ensure_dirs().is_ok();
    checks.push((
        "directories",
        dirs_ok,
        format!(
            "data={} logs={}",
            paths.data_dir.display(),
            paths.log_dir.display()
        ),
    ));

    let dl_dir = config.resolved_download_dir();
    let dl_ok = std::fs::create_dir_all(&dl_dir).is_ok();
    checks.push(("download_dir", dl_ok, dl_dir.display().to_string()));

    let daemon_res = IpcClient::connect(&paths.socket_path, "bark-doctor").await;
    let daemon_ok = daemon_res.is_ok();
    let daemon_msg = match daemon_res {
        Ok(c) => format!(
            "running (v{}, protocol {})",
            c.daemon_info().daemon_version,
            c.daemon_info().protocol
        ),
        Err(e) => format!("not running ({e})"),
    };
    checks.push(("daemon", daemon_ok, daemon_msg));

    let term_msg = format!(
        "tty={} color={} width={}",
        out.is_tty, out.color, out.term_width
    );
    checks.push(("terminal", true, term_msg));

    if let Some(bundle) = bundle_path {
        let mut report = String::new();
        report.push_str(&format!("Bark Torrent v{}\n", env!("CARGO_PKG_VERSION")));
        for (name, ok, msg) in &checks {
            let line = format!("[{}] {name}: {msg}\n", if *ok { "OK" } else { "WARN" });
            if no_redact {
                report.push_str(&line);
            } else {
                report.push_str(&redact_home(&line));
            }
        }
        report.push_str("\n--- Redacted Config ---\n");
        if let Ok(toml_s) = toml::to_string_pretty(&config.redacted()) {
            let text = if no_redact {
                toml_s
            } else {
                redact_home(&toml_s)
            };
            report.push_str(&text);
        }
        std::fs::write(bundle, report).map_err(|e| CliError::from_core(CoreError::Io(e)))?;
    }

    if out.json {
        let items: Vec<serde_json::Value> = checks
            .iter()
            .map(|(n, ok, m)| serde_json::json!({ "name": n, "ok": ok, "detail": m }))
            .collect();
        println!("{}", serde_json::json!({ "ok": true, "checks": items }));
    } else {
        for (name, ok, msg) in &checks {
            let icon = if *ok { "✔" } else { "⚠" };
            println!("{icon} {name}: {msg}");
        }
        if let Some(b) = bundle_path {
            println!("Wrote diagnostic bundle to {}", b.display());
        }
    }
    Ok(0)
}

fn handle_backup(paths: &AppPaths, archive: &Path, out: OutputContext) -> Result<u8, CliError> {
    let stage = tempfile::tempdir().map_err(|e| CliError::from_core(CoreError::Io(e)))?;
    if paths.config_file.exists() {
        std::fs::copy(&paths.config_file, stage.path().join("config.toml"))
            .map_err(|e| CliError::from_core(CoreError::Io(e)))?;
    }
    if paths.db_path().exists() {
        std::fs::copy(paths.db_path(), stage.path().join("bark.db"))
            .map_err(|e| CliError::from_core(CoreError::Io(e)))?;
    }

    let status = std::process::Command::new("tar")
        .arg("-czf")
        .arg(archive)
        .arg("-C")
        .arg(stage.path())
        .arg(".")
        .status()
        .map_err(|e| CliError::simple(ErrorCode::Io, format!("failed to run tar: {e}"), None))?;
    if !status.success() {
        return Err(CliError::simple(
            ErrorCode::Io,
            "tar backup command failed",
            None,
        ));
    }

    if out.json {
        println!("{}", serde_json::json!({ "ok": true, "backup": archive }));
    } else {
        println!("Backup written to {}", archive.display());
    }
    Ok(0)
}

fn handle_restore(
    paths: &AppPaths,
    archive: &Path,
    yes: bool,
    out: OutputContext,
) -> Result<u8, CliError> {
    if !archive.exists() {
        return Err(CliError::simple(
            ErrorCode::NotFound,
            format!("backup archive not found: {}", archive.display()),
            None,
        ));
    }
    if !confirm_destructive(
        &format!("Restore Bark config and state from {}?", archive.display()),
        yes,
    ) {
        return Err(CliError::cancelled(
            "restore cancelled",
            Some("Pass `-y` / `--yes` to confirm restore in non-interactive mode."),
        ));
    }

    paths.ensure_dirs().map_err(CliError::from_core)?;
    let stage = tempfile::tempdir().map_err(|e| CliError::from_core(CoreError::Io(e)))?;
    let status = std::process::Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(stage.path())
        .status()
        .map_err(|e| CliError::simple(ErrorCode::Io, format!("failed to run tar: {e}"), None))?;
    if !status.success() {
        return Err(CliError::simple(
            ErrorCode::Io,
            "tar restore command failed",
            None,
        ));
    }

    let cfg_src = stage.path().join("config.toml");
    if cfg_src.exists() {
        std::fs::copy(cfg_src, &paths.config_file)
            .map_err(|e| CliError::from_core(CoreError::Io(e)))?;
    }
    let db_src = stage.path().join("bark.db");
    if db_src.exists() {
        std::fs::copy(db_src, paths.db_path())
            .map_err(|e| CliError::from_core(CoreError::Io(e)))?;
    }

    if out.json {
        println!(
            "{}",
            serde_json::json!({ "ok": true, "restored_from": archive })
        );
    } else {
        println!("Restored state from {}", archive.display());
    }
    Ok(0)
}

fn redact_home(input: &str) -> String {
    if let Some(home) = std::env::var_os("HOME") {
        let h = home.to_string_lossy();
        if !h.is_empty() {
            return input.replace(h.as_ref(), "~");
        }
    }
    input.to_owned()
}

fn print_ascii_splash() {
    let banner = include_str!("../../../assets/branding/bark_torrent_dog_ascii.txt");
    eprintln!("{banner}");
    eprintln!(
        "Bark Torrent v{} — {}\n",
        env!("CARGO_PKG_VERSION"),
        shorten_home(&std::env::current_dir().unwrap_or_default())
    );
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
    fn cli_parses_add_with_options() {
        let cli = Cli::try_parse_from([
            "bark",
            "add",
            "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567",
            "--paused",
            "--sequential",
            "--label",
            "linux",
            "--limit-down",
            "5M",
            "--wait",
            "--json",
        ])
        .unwrap();
        assert!(cli.json);
        assert!(matches!(cli.command, Some(Command::Add(_))));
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
