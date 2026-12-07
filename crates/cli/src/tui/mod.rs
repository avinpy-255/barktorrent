//! Interactive Claude Code-style terminal UI (`§13`).

pub mod slash;
#[cfg(test)]
mod snapshots;
pub mod splash;
pub mod state;
pub mod terminal;
pub mod theme;
pub mod ui;

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use bark_core::config::set_config_key;
use bark_core::{parse_rate, AppPaths, Config};
use bark_daemon::convert::{event_to_proto, snapshot_to_proto};
use bark_daemon::ipc::IpcClient;
use bark_proto::{
    AddOptionsDto, Event, FileChange, FilePriority, NoticeLevel, RateLimits, SelectorDto,
    TorrentId, TorrentOptionsPatch, TorrentSourceDto, TorrentState,
};
use crossterm::event::{
    self, Event as CrosstermEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEvent, MouseEventKind,
};
use tokio::sync::mpsc;
use tui_textarea::TextArea;

use crate::client::{Backend, CliError};
use crate::tui::slash::{complete_input, extract_pasted_sources, parse_prompt_line, SlashCommand};
use crate::tui::splash::show_splash;
use crate::tui::state::{
    copy_to_clipboard, open_with_os, ActiveDialog, CompletionPopup, DetailsTab, Focus,
    PromptHistory, TuiState,
};
use crate::tui::terminal::TerminalGuard;
use crate::tui::theme::Theme;
use crate::tui::ui::{render, UiHitRegions};

/// Launches the full-screen interactive TUI (`§13`).
pub async fn run_tui(
    paths: &AppPaths,
    config: &Config,
    embedded: bool,
    no_autostart: bool,
    config_override: Option<&Path>,
    socket_override: Option<&Path>,
    force_splash: bool,
) -> Result<u8, CliError> {
    let mut backend = Backend::connect(
        paths,
        config,
        embedded,
        no_autostart,
        config_override,
        socket_override,
    )
    .await?;

    let theme = Theme::from_config(&config.tui.theme, &config.tui.color);
    let history = PromptHistory::load(paths.data_dir.join("history"), config.tui.history_size);
    let mut state = TuiState::new(config.clone(), theme, history);

    let (mut events_rx, initial_snap) = connect_event_stream(&mut backend, paths).await?;
    state.apply_snapshot(initial_snap);

    let mut guard = TerminalGuard::enter(config.tui.mouse, paths.log_dir.join("daemon.log"))
        .map_err(|e| {
            CliError::simple(
                bark_proto::ErrorCode::Io,
                format!("failed to initialize terminal UI: {e}"),
                None,
            )
        })?;

    let splash_marker = paths.data_dir.join(".splash_seen");
    let should_splash = force_splash || (config.tui.splash_on_first_run && !splash_marker.exists());
    if should_splash {
        let dl = config.resolved_download_dir();
        let _ = show_splash(guard.terminal_mut(), &state.theme, &dl);
        let _ = paths.ensure_dirs();
        let _ = std::fs::write(&splash_marker, "1");
    }

    let exit_code = run_event_loop(
        &mut guard,
        &mut state,
        &mut backend,
        &mut events_rx,
        paths,
        embedded,
    )
    .await;

    let _ = guard.restore();
    if state.stop_daemon_on_quit {
        let _ = backend.daemon_shutdown().await;
    }
    backend.finish().await;
    exit_code
}

async fn connect_event_stream(
    backend: &mut Backend,
    paths: &AppPaths,
) -> Result<(mpsc::Receiver<Event>, bark_proto::SessionSnapshot), CliError> {
    match backend {
        Backend::Daemon(_) => {
            let sub_client = IpcClient::connect(&paths.socket_path, "bark-tui-events")
                .await
                .map_err(CliError::from_ipc)?;
            let (snap, rx) = sub_client.subscribe().await.map_err(CliError::from_ipc)?;
            Ok((rx, snap))
        }
        Backend::Embedded { session } => {
            let snap = snapshot_to_proto(&session.snapshot());
            let mut b_rx = session.subscribe();
            let embedded_session = session.clone();
            let (tx, rx) = mpsc::channel(256);
            tokio::spawn(async move {
                loop {
                    match b_rx.recv().await {
                        Ok(seq_ev) => {
                            if tx.send(event_to_proto(seq_ev.event)).await.is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            let fresh = snapshot_to_proto(&embedded_session.snapshot());
                            if tx.send(Event::Snapshot(fresh)).await.is_err() {
                                break;
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            Ok((rx, snap))
        }
    }
}

async fn run_event_loop(
    guard: &mut TerminalGuard,
    state: &mut TuiState,
    backend: &mut Backend,
    events_rx: &mut mpsc::Receiver<Event>,
    paths: &AppPaths,
    embedded: bool,
) -> Result<u8, CliError> {
    let mut textarea = new_textarea();
    let mut hits = UiHitRegions::default();
    let mut spinner_clock = tokio::time::interval(Duration::from_millis(80));
    let mut reconnect_backoff = Duration::from_millis(500);
    let mut next_reconnect_at: Option<Instant> = None;

    #[cfg(unix)]
    let (mut sigterm, mut sighup) = {
        use tokio::signal::unix::{signal, SignalKind};
        (
            signal(SignalKind::terminate()).ok(),
            signal(SignalKind::hangup()).ok(),
        )
    };

    while !state.should_quit {
        let term_size = guard.terminal_mut().size().unwrap_or_default();
        if term_size.height < 30 && !state.banner_collapsed {
            state.banner_collapsed = true;
        }

        guard
            .terminal_mut()
            .draw(|f| {
                hits = render(f, state, &textarea);
            })
            .map_err(|e| {
                CliError::simple(
                    bark_proto::ErrorCode::Io,
                    format!("TUI render failed: {e}"),
                    None,
                )
            })?;

        // Drain pending daemon events cleanly before waiting.
        while let Ok(ev) = events_rx.try_recv() {
            state.apply_event(ev);
        }

        // Poll terminal input frequently for snappy interaction (<25ms).
        if event::poll(Duration::from_millis(25)).unwrap_or(false) {
            if let Ok(ct_ev) = event::read() {
                match ct_ev {
                    CrosstermEvent::Key(key) if key.kind == KeyEventKind::Press => {
                        state.clear_sticky_error_on_keypress();
                        if key.code == KeyCode::Char('z')
                            && key.modifiers.contains(KeyModifiers::CONTROL)
                        {
                            let _ = guard.suspend();
                            eprintln!("[bark suspended — press Enter to return to TUI]");
                            let mut buf = String::new();
                            let _ = std::io::stdin().read_line(&mut buf);
                            let _ = guard.resume();
                            continue;
                        }
                        handle_key_event(key, state, &mut textarea, backend, paths).await;
                    }
                    CrosstermEvent::Mouse(mouse) => {
                        handle_mouse_event(mouse, state, &hits, backend).await;
                    }
                    CrosstermEvent::Paste(raw) => {
                        handle_paste_event(&raw, state, &mut textarea);
                    }
                    CrosstermEvent::Resize(_, _) => {}
                    _ => {}
                }
            }
            continue;
        }

        #[cfg(unix)]
        {
            tokio::select! {
                _ = spinner_clock.tick() => {
                    state.spinner_tick = state.spinner_tick.wrapping_add(1);
                    state.expire_notices();
                }
                maybe_ev = events_rx.recv() => {
                    match maybe_ev {
                        Some(ev) => state.apply_event(ev),
                        None if !embedded && !state.stop_daemon_on_quit => {
                            state.connected = false;
                            state.reconnecting = true;
                            if next_reconnect_at.is_none() {
                                next_reconnect_at = Some(Instant::now() + reconnect_backoff);
                            }
                            state.set_notice(
                                NoticeLevel::Warning,
                                "Disconnected from daemon — reconnecting…",
                            );
                        }
                        None => {}
                    }
                }
                _ = async {
                    if let Some(ref mut s) = sigterm {
                        s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    state.should_quit = true;
                }
                _ = async {
                    if let Some(ref mut s) = sighup {
                        s.recv().await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    state.should_quit = true;
                }
            }
        }

        #[cfg(not(unix))]
        {
            tokio::select! {
                _ = spinner_clock.tick() => {
                    state.spinner_tick = state.spinner_tick.wrapping_add(1);
                    state.expire_notices();
                }
                maybe_ev = events_rx.recv() => {
                    match maybe_ev {
                        Some(ev) => state.apply_event(ev),
                        None if !embedded && !state.stop_daemon_on_quit => {
                            state.connected = false;
                            state.reconnecting = true;
                            if next_reconnect_at.is_none() {
                                next_reconnect_at = Some(Instant::now() + reconnect_backoff);
                            }
                            state.set_notice(
                                NoticeLevel::Warning,
                                "Disconnected from daemon — reconnecting…",
                            );
                        }
                        None => {}
                    }
                }
            }
        }

        if let Some(when) = next_reconnect_at {
            if Instant::now() >= when {
                match IpcClient::connect(&paths.socket_path, "bark-tui").await {
                    Ok(new_cmd) => {
                        *backend = Backend::Daemon(new_cmd);
                        if let Ok((new_rx, snap)) = connect_event_stream(backend, paths).await {
                            *events_rx = new_rx;
                            state.apply_snapshot(snap);
                            state.set_notice(NoticeLevel::Success, "Reconnected to daemon");
                            reconnect_backoff = Duration::from_millis(500);
                            next_reconnect_at = None;
                        } else {
                            reconnect_backoff = (reconnect_backoff * 2).min(Duration::from_secs(5));
                            next_reconnect_at = Some(Instant::now() + reconnect_backoff);
                        }
                    }
                    Err(_) => {
                        reconnect_backoff = (reconnect_backoff * 2).min(Duration::from_secs(5));
                        next_reconnect_at = Some(Instant::now() + reconnect_backoff);
                    }
                }
            }
        }
    }

    Ok(0)
}

fn new_textarea() -> TextArea<'static> {
    let mut ta = TextArea::default();
    ta.set_cursor_line_style(ratatui::style::Style::default());
    ta
}

fn textarea_text(ta: &TextArea<'_>) -> String {
    ta.lines().join("\n")
}

fn set_textarea_text(ta: &mut TextArea<'static>, text: &str) {
    *ta = TextArea::from(text.lines().map(str::to_owned).collect::<Vec<_>>());
    if text.ends_with('\n') || text.is_empty() {
        ta.move_cursor(tui_textarea::CursorMove::End);
    } else {
        ta.move_cursor(tui_textarea::CursorMove::Bottom);
        ta.move_cursor(tui_textarea::CursorMove::End);
    }
    ta.set_cursor_line_style(ratatui::style::Style::default());
}

fn handle_paste_event(raw: &str, state: &mut TuiState, textarea: &mut TextArea<'static>) {
    if let Some(sources) = extract_pasted_sources(raw) {
        if sources.len() >= 2 {
            state.dialog = Some(ActiveDialog::ConfirmMultiPaste { sources, yes: true });
            return;
        }
    }
    state.focus = Focus::Prompt;
    textarea.insert_str(raw);
}

async fn handle_key_event(
    key: KeyEvent,
    state: &mut TuiState,
    textarea: &mut TextArea<'static>,
    backend: &mut Backend,
    paths: &AppPaths,
) {
    // Ctrl+C closes an active dialog first, otherwise exits cleanly (§13.7).
    if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
        if state.dialog.take().is_some() {
            return;
        }
        if state.reverse_search.take().is_some() || state.completion.take().is_some() {
            return;
        }
        state.should_quit = true;
        return;
    }

    if key.code == KeyCode::Char('l') && key.modifiers.contains(KeyModifiers::CONTROL) {
        return;
    }

    if key.code == KeyCode::Char('b') && key.modifiers.contains(KeyModifiers::CONTROL) {
        state.banner_collapsed = !state.banner_collapsed;
        return;
    }

    if state.dialog.is_some() {
        handle_dialog_key(key, state, backend, paths).await;
        return;
    }

    match state.focus {
        Focus::Prompt => handle_prompt_key(key, state, textarea, backend, paths).await,
        Focus::Details => handle_details_key(key, state, backend).await,
        Focus::List => handle_list_key(key, state, textarea, backend, paths).await,
    }
}

fn key_matches_binding(key: KeyEvent, binding: &str) -> bool {
    let b = binding.trim();
    if let Some(ch) = b.strip_prefix("ctrl+").or_else(|| b.strip_prefix("Ctrl+")) {
        if let Some(c) = ch.chars().next() {
            return key.modifiers.contains(KeyModifiers::CONTROL)
                && key.code == KeyCode::Char(c.to_ascii_lowercase());
        }
    }
    if b.eq_ignore_ascii_case("enter") {
        return key.code == KeyCode::Enter;
    }
    if b.eq_ignore_ascii_case("space") {
        return key.code == KeyCode::Char(' ');
    }
    if b.len() == 1 {
        let target = b.chars().next().unwrap();
        return !key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(target);
    }
    false
}

fn binding_for<'a>(state: &'a TuiState, action: &str, default_key: &'a str) -> &'a str {
    state
        .config
        .tui
        .keys
        .get(action)
        .map(String::as_str)
        .unwrap_or(default_key)
}

async fn handle_list_key(
    key: KeyEvent,
    state: &mut TuiState,
    textarea: &mut TextArea<'static>,
    backend: &mut Backend,
    paths: &AppPaths,
) {
    if key.code == KeyCode::Char('f') && key.modifiers.contains(KeyModifiers::CONTROL) {
        state.focus = Focus::Prompt;
        set_textarea_text(textarea, "/filter ");
        return;
    }

    if key_matches_binding(key, binding_for(state, "quit", "q")) {
        state.should_quit = true;
        return;
    }
    if key_matches_binding(key, binding_for(state, "prompt", "/")) {
        state.focus = Focus::Prompt;
        set_textarea_text(textarea, "/");
        return;
    }
    if key_matches_binding(key, binding_for(state, "add", "a")) {
        state.focus = Focus::Prompt;
        set_textarea_text(textarea, "/add ");
        return;
    }
    if key_matches_binding(key, binding_for(state, "help", "?")) {
        state.dialog = Some(ActiveDialog::HelpOverlay {
            scroll: 0,
            filter: None,
        });
        return;
    }
    if key_matches_binding(key, binding_for(state, "details", "enter")) {
        if let Some(id) = state.selected_id {
            state.details_open = !state.details_open;
            if state.details_open {
                refresh_details(id, state, backend).await;
            }
        }
        return;
    }

    if key.code == KeyCode::Esc && state.details_open {
        state.details_open = false;
        return;
    }

    match key.code {
        KeyCode::Up | KeyCode::Char('k') => {
            state.move_selection(-1);
            if state.details_open {
                if let Some(id) = state.selected_id {
                    refresh_details(id, state, backend).await;
                }
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            state.move_selection(1);
            if state.details_open {
                if let Some(id) = state.selected_id {
                    refresh_details(id, state, backend).await;
                }
            }
        }
        KeyCode::PageUp => state.move_selection(-10),
        KeyCode::PageDown => state.move_selection(10),
        KeyCode::Home | KeyCode::Char('g') => state.jump_top(),
        KeyCode::End | KeyCode::Char('G') => state.jump_bottom(),
        KeyCode::Tab if state.details_open => {
            state.focus = Focus::Details;
        }
        KeyCode::Char(' ') => {
            if let Some(id) = state.selected_id {
                if !state.marked.remove(&id) {
                    state.marked.insert(id);
                }
            }
        }
        _ if key_matches_binding(key, binding_for(state, "pause", "p")) => {
            let ids = state.action_target_ids();
            if ids.is_empty() {
                return;
            }
            let all_paused = ids.iter().all(|id| {
                state
                    .torrents
                    .iter()
                    .find(|t| t.id == *id)
                    .is_some_and(|t| t.state == TorrentState::Paused)
            });
            let sel = SelectorDto::Many(ids.clone());
            let res = if all_paused {
                backend.resume(sel, false).await
            } else {
                backend.pause(sel).await
            };
            match res {
                Ok(_) => state.set_notice(
                    NoticeLevel::Success,
                    if all_paused {
                        format!("Resumed {} torrent(s)", ids.len())
                    } else {
                        format!("Paused {} torrent(s)", ids.len())
                    },
                ),
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            }
        }
        _ if key_matches_binding(key, binding_for(state, "remove", "d")) => {
            let ids = state.action_target_ids();
            if !ids.is_empty() {
                let names = ids
                    .iter()
                    .map(|id| {
                        state
                            .torrents
                            .iter()
                            .find(|t| t.id == *id)
                            .map(|t| t.name.clone())
                            .unwrap_or_else(|| format!("#{id}"))
                    })
                    .collect();
                state.dialog = Some(ActiveDialog::ConfirmRemove {
                    ids,
                    names,
                    selected_btn: 2, // Default Cancel (§13.7)
                });
            }
        }
        _ if key_matches_binding(key, binding_for(state, "recheck", "r")) => {
            let ids = state.action_target_ids();
            if !ids.is_empty() {
                state.dialog = Some(ActiveDialog::ConfirmRecheck { ids, yes: false });
            }
        }
        _ if key_matches_binding(key, binding_for(state, "limits", "l")) => {
            if let Some(t) = state.selected_torrent().cloned() {
                state.dialog = Some(ActiveDialog::LimitPrompt {
                    id: t.id,
                    name: t.name,
                    down_input: "unlimited".to_owned(),
                    up_input: "unlimited".to_owned(),
                    field: 0,
                });
            }
        }
        _ if key_matches_binding(key, binding_for(state, "sort", "s")) => {
            state.cycle_sort_field();
            state.set_notice(
                NoticeLevel::Info,
                format!("Sorted by {:?}", state.sort_field).to_ascii_lowercase(),
            );
        }
        _ if key_matches_binding(key, binding_for(state, "reverse_sort", "S")) => {
            state.toggle_sort_dir();
            state.set_notice(NoticeLevel::Info, "Reversed sort order");
        }
        _ if key_matches_binding(key, binding_for(state, "filter", "f")) => {
            let labels = state.distinct_labels();
            state.dialog = Some(ActiveDialog::FilterPopup {
                selected_state: 0,
                selected_label: 0,
                column: 0,
                labels,
            });
        }
        _ if key_matches_binding(key, binding_for(state, "alt_speed", "t")) => {
            let next = !state.stats.alt_speed;
            match backend.set_alt_speed(next).await {
                Ok(()) => {
                    state.stats.alt_speed = next;
                    state.set_notice(
                        NoticeLevel::Success,
                        if next {
                            "Alt speed enabled"
                        } else {
                            "Alt speed disabled"
                        },
                    );
                }
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            }
        }
        _ => {
            let _ = paths;
        }
    }
}

async fn handle_details_key(key: KeyEvent, state: &mut TuiState, backend: &mut Backend) {
    match key.code {
        KeyCode::Esc => {
            state.focus = Focus::List;
            state.details_open = false;
        }
        KeyCode::Tab => state.details_tab = state.details_tab.next(),
        KeyCode::BackTab => state.details_tab = state.details_tab.prev(),
        KeyCode::Char('1') => state.details_tab = DetailsTab::Files,
        KeyCode::Char('2') => state.details_tab = DetailsTab::Peers,
        KeyCode::Char('3') => state.details_tab = DetailsTab::Trackers,
        KeyCode::Char('4') => state.details_tab = DetailsTab::Info,
        KeyCode::Char('q') => state.focus = Focus::List,
        KeyCode::Up | KeyCode::Char('k') => {
            if state.details_tab == DetailsTab::Files {
                state.details_file_cursor = state.details_file_cursor.saturating_sub(1);
            } else {
                state.details_scroll = state.details_scroll.saturating_sub(1);
            }
        }
        KeyCode::Down | KeyCode::Char('j') => {
            if state.details_tab == DetailsTab::Files {
                let len = state.details.as_ref().map_or(0, |d| d.files.len());
                if state.details_file_cursor + 1 < len {
                    state.details_file_cursor += 1;
                }
            } else {
                state.details_scroll = state.details_scroll.saturating_add(1);
            }
        }
        KeyCode::Char(' ') if state.details_tab == DetailsTab::Files => {
            if let Some(d) = state.details.clone() {
                if let Some(f) = d.files.get(state.details_file_cursor) {
                    let next = if f.priority == FilePriority::Skip {
                        FilePriority::Normal
                    } else {
                        FilePriority::Skip
                    };
                    if let Err(e) = backend
                        .set_files(
                            d.id,
                            vec![FileChange {
                                index: f.index,
                                priority: next,
                            }],
                        )
                        .await
                    {
                        state.set_notice(NoticeLevel::Error, e.message);
                    } else {
                        refresh_details(d.id, state, backend).await;
                    }
                }
            }
        }
        KeyCode::Char('+') | KeyCode::Char('=') if state.details_tab == DetailsTab::Files => {
            change_file_priority(state, backend, true).await;
        }
        KeyCode::Char('-') if state.details_tab == DetailsTab::Files => {
            change_file_priority(state, backend, false).await;
        }
        KeyCode::Char('o') => {
            if let Some(ref d) = state.details {
                let target = if state.details_tab == DetailsTab::Files {
                    d.files
                        .get(state.details_file_cursor)
                        .map(|f| d.save_path.join(&f.path))
                        .unwrap_or_else(|| d.save_path.clone())
                } else {
                    d.save_path.clone()
                };
                match open_with_os(&target) {
                    Ok(()) => state
                        .set_notice(NoticeLevel::Success, format!("Opened {}", target.display())),
                    Err(e) => state.set_notice(NoticeLevel::Error, e),
                }
            }
        }
        KeyCode::Char('c') if state.details_tab == DetailsTab::Info => {
            if let Some(ref d) = state.details {
                match copy_to_clipboard(&d.info_hash) {
                    Ok(()) => state.set_notice(NoticeLevel::Success, "Copied info hash"),
                    Err(e) => state.set_notice(NoticeLevel::Error, e),
                }
            }
        }
        KeyCode::Char('m') if state.details_tab == DetailsTab::Info => {
            if let Some(ref d) = state.details {
                match copy_to_clipboard(&d.magnet) {
                    Ok(()) => state.set_notice(NoticeLevel::Success, "Copied magnet URI"),
                    Err(e) => state.set_notice(NoticeLevel::Error, e),
                }
            }
        }
        _ => {}
    }
}

async fn change_file_priority(state: &mut TuiState, backend: &mut Backend, up: bool) {
    let Some(d) = state.details.clone() else {
        return;
    };
    let Some(f) = d.files.get(state.details_file_cursor) else {
        return;
    };
    let next = match (f.priority, up) {
        (FilePriority::Skip, true) => FilePriority::Low,
        (FilePriority::Low, true) => FilePriority::Normal,
        (FilePriority::Normal, true) | (FilePriority::High, true) => FilePriority::High,
        (FilePriority::High, false) => FilePriority::Normal,
        (FilePriority::Normal, false) => FilePriority::Low,
        (FilePriority::Low, false) | (FilePriority::Skip, false) => FilePriority::Skip,
    };
    match backend
        .set_files(
            d.id,
            vec![FileChange {
                index: f.index,
                priority: next,
            }],
        )
        .await
    {
        Ok(()) => refresh_details(d.id, state, backend).await,
        Err(e) => state.set_notice(NoticeLevel::Error, e.message),
    }
}

async fn handle_prompt_key(
    key: KeyEvent,
    state: &mut TuiState,
    textarea: &mut TextArea<'static>,
    backend: &mut Backend,
    paths: &AppPaths,
) {
    if let Some(ref mut query) = state.reverse_search {
        match key.code {
            KeyCode::Esc => state.reverse_search = None,
            KeyCode::Enter => {
                if let Some(matched) = state.history.search_reverse(query).map(str::to_owned) {
                    set_textarea_text(textarea, &matched);
                }
                state.reverse_search = None;
            }
            KeyCode::Backspace => {
                query.pop();
            }
            KeyCode::Char(c) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                query.push(c);
            }
            _ => {}
        }
        return;
    }

    if key.code == KeyCode::Char('r') && key.modifiers.contains(KeyModifiers::CONTROL) {
        state.reverse_search = Some(String::new());
        state.completion = None;
        return;
    }

    if key.code == KeyCode::Esc {
        if state.completion.take().is_some() {
            return;
        }
        state.history.reset_cursor();
        state.focus = Focus::List;
        return;
    }

    if key.code == KeyCode::Tab {
        if let Some(ref mut popup) = state.completion {
            if !popup.items.is_empty() {
                popup.selected = (popup.selected + 1) % popup.items.len();
                let chosen = popup.items[popup.selected].insert_text.clone();
                set_textarea_text(textarea, &chosen);
                return;
            }
        }
        let items = complete_input(&textarea_text(textarea), state);
        if items.len() == 1 {
            set_textarea_text(textarea, &items[0].insert_text);
            state.completion = None;
        } else if !items.is_empty() {
            set_textarea_text(textarea, &items[0].insert_text);
            state.completion = Some(CompletionPopup { items, selected: 0 });
        }
        return;
    }

    if key.code == KeyCode::Up {
        if let Some(ref mut popup) = state.completion {
            if !popup.items.is_empty() {
                popup.selected = if popup.selected == 0 {
                    popup.items.len() - 1
                } else {
                    popup.selected - 1
                };
                return;
            }
        }
        let cur = textarea_text(textarea);
        if let Some(prev) = state.history.prev(&cur) {
            set_textarea_text(textarea, &prev);
        }
        return;
    }

    if key.code == KeyCode::Down {
        if let Some(ref mut popup) = state.completion {
            if !popup.items.is_empty() {
                popup.selected = (popup.selected + 1) % popup.items.len();
                return;
            }
        }
        if let Some(next) = state.history.next() {
            set_textarea_text(textarea, &next);
        }
        return;
    }

    if key.code == KeyCode::Enter && !key.modifiers.contains(KeyModifiers::SHIFT) {
        if let Some(popup) = state.completion.take() {
            if let Some(item) = popup.items.get(popup.selected) {
                set_textarea_text(textarea, &item.insert_text);
                if !item.insert_text.ends_with(' ') {
                    // Ready for immediate execution if complete command.
                } else {
                    return;
                }
            }
        }
        let line = textarea_text(textarea);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            state.focus = Focus::List;
            return;
        }
        state.history.push(&line);
        set_textarea_text(textarea, "");
        execute_prompt_input(trimmed, state, backend, paths).await;
        if state.dialog.is_none() {
            state.focus = Focus::List;
        }
        return;
    }

    state.completion = None;

    // Emacs editing shortcuts supported by tui-textarea / mapped cleanly (§13.5).
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        match key.code {
            KeyCode::Char('a') => {
                textarea.move_cursor(tui_textarea::CursorMove::Head);
                return;
            }
            KeyCode::Char('e') => {
                textarea.move_cursor(tui_textarea::CursorMove::End);
                return;
            }
            KeyCode::Char('k') => {
                textarea.delete_line_by_end();
                return;
            }
            KeyCode::Char('u') => {
                textarea.delete_line_by_head();
                return;
            }
            KeyCode::Char('w') => {
                textarea.delete_word();
                return;
            }
            _ => {}
        }
    }
    if key.modifiers.contains(KeyModifiers::ALT) {
        match key.code {
            KeyCode::Char('b') => {
                textarea.move_cursor(tui_textarea::CursorMove::WordBack);
                return;
            }
            KeyCode::Char('f') => {
                textarea.move_cursor(tui_textarea::CursorMove::WordForward);
                return;
            }
            _ => {}
        }
    }

    textarea.input(key);
}

async fn execute_prompt_input(
    line: &str,
    state: &mut TuiState,
    backend: &mut Backend,
    paths: &AppPaths,
) {
    let cmd = match parse_prompt_line(line) {
        Ok(c) => c,
        Err(msg) => {
            state.set_notice(NoticeLevel::Error, msg);
            return;
        }
    };

    match cmd {
        SlashCommand::Add {
            source,
            paused,
            to,
            sequential,
            show_dialog,
        } => {
            let dto_src = if source.starts_with("magnet:") {
                TorrentSourceDto::Magnet(source)
            } else if source.starts_with("http://") || source.starts_with("https://") {
                TorrentSourceDto::Url(source)
            } else {
                TorrentSourceDto::File(bark_core::paths::expand_tilde(&source))
            };
            let opts = AddOptionsDto {
                save_path: to,
                paused,
                sequential,
                ..Default::default()
            };
            match backend.add(dto_src, opts).await {
                Ok(out) => {
                    state.set_notice(
                        NoticeLevel::Success,
                        format!("Added \"{}\" (id {})", out.name, out.id),
                    );
                    if show_dialog && !out.duplicate {
                        if let Ok(details) = backend.get(out.id).await {
                            let selected: HashSet<usize> =
                                details.files.iter().map(|f| f.index).collect();
                            state.dialog = Some(ActiveDialog::AddFileSelect {
                                id: out.id,
                                name: details.name,
                                files: details.files,
                                selected,
                                cursor: 0,
                            });
                        }
                    }
                }
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            }
        }
        SlashCommand::List { state: st } => {
            state.state_filter = st;
            if st.is_none() {
                state.label_filter = None;
                state.name_filter.clear();
                state.set_notice(NoticeLevel::Info, "Cleared all filters");
            } else {
                state.set_notice(NoticeLevel::Info, "Applied state filter");
            }
            state.ensure_valid_selection();
        }
        SlashCommand::Info { selector } => match backend.resolve_one(selector).await {
            Ok(id) => {
                state.selected_id = Some(id);
                state.details_open = true;
                refresh_details(id, state, backend).await;
            }
            Err(e) => state.set_notice(NoticeLevel::Error, e.message),
        },
        SlashCommand::Pause { selector } => {
            let sel = selector.unwrap_or_else(|| SelectorDto::Many(state.action_target_ids()));
            match backend.pause(sel).await {
                Ok(res) => state.set_notice(
                    NoticeLevel::Success,
                    format!("Paused {} torrent(s)", res.succeeded.len()),
                ),
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            }
        }
        SlashCommand::Resume { selector } => {
            let sel = selector.unwrap_or_else(|| SelectorDto::Many(state.action_target_ids()));
            match backend.resume(sel, false).await {
                Ok(res) => state.set_notice(
                    NoticeLevel::Success,
                    format!("Resumed {} torrent(s)", res.succeeded.len()),
                ),
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            }
        }
        SlashCommand::Remove {
            selector,
            delete_files,
        } => {
            let ids = match selector {
                Some(SelectorDto::One(id)) => vec![id],
                Some(SelectorDto::Many(ids)) => ids,
                Some(SelectorDto::All) => state.torrents.iter().map(|t| t.id).collect(),
                Some(other) => {
                    if let Ok(id) = backend.resolve_one(other).await {
                        vec![id]
                    } else {
                        Vec::new()
                    }
                }
                None => state.action_target_ids(),
            };
            if ids.is_empty() {
                state.set_notice(NoticeLevel::Warning, "No matching torrent selected");
                return;
            }
            let names = ids
                .iter()
                .map(|id| {
                    state
                        .torrents
                        .iter()
                        .find(|t| t.id == *id)
                        .map(|t| t.name.clone())
                        .unwrap_or_else(|| format!("#{id}"))
                })
                .collect();
            state.dialog = Some(ActiveDialog::ConfirmRemove {
                ids,
                names,
                selected_btn: if delete_files { 1 } else { 2 },
            });
        }
        SlashCommand::Recheck { selector } => {
            let sel = selector.unwrap_or_else(|| SelectorDto::Many(state.action_target_ids()));
            match backend.recheck(sel).await {
                Ok(res) => state.set_notice(
                    NoticeLevel::Success,
                    format!("Recheck queued for {} torrent(s)", res.succeeded.len()),
                ),
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            }
        }
        SlashCommand::Move { selector, dest } => match backend.resolve_one(selector).await {
            Ok(id) => match backend.move_storage(id, dest.clone()).await {
                Ok(()) => state.set_notice(
                    NoticeLevel::Success,
                    format!("Moved #{id} to {}", dest.display()),
                ),
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            },
            Err(e) => state.set_notice(NoticeLevel::Error, e.message),
        },
        SlashCommand::Rename { selector, name } => match backend.resolve_one(selector).await {
            Ok(id) => {
                match backend
                    .set_options(
                        id,
                        TorrentOptionsPatch {
                            name: Some(name.clone()),
                            ..Default::default()
                        },
                    )
                    .await
                {
                    Ok(()) => state
                        .set_notice(NoticeLevel::Success, format!("Renamed #{id} to \"{name}\"")),
                    Err(e) => state.set_notice(NoticeLevel::Error, e.message),
                }
            }
            Err(e) => state.set_notice(NoticeLevel::Error, e.message),
        },
        SlashCommand::Trackers {
            selector,
            add,
            remove,
        } => match backend.resolve_one(selector).await {
            Ok(id) => {
                if add.is_none() && remove.is_none() {
                    state.selected_id = Some(id);
                    state.details_open = true;
                    state.details_tab = DetailsTab::Trackers;
                    refresh_details(id, state, backend).await;
                } else {
                    let res = backend
                        .trackers_edit(id, add.map(|u| vec![u]), remove.map(|u| vec![u]))
                        .await;
                    match res {
                        Ok(()) => {
                            state.set_notice(
                                NoticeLevel::Success,
                                format!("Updated trackers on #{id}"),
                            );
                            if state.details_open && state.selected_id == Some(id) {
                                refresh_details(id, state, backend).await;
                            }
                        }
                        Err(e) => state.set_notice(NoticeLevel::Error, e.message),
                    }
                }
            }
            Err(e) => state.set_notice(NoticeLevel::Error, e.message),
        },
        SlashCommand::LimitGlobal { down, up } => {
            let mut limits = RateLimits {
                download_bps: parse_rate(&state.config.limits.download).unwrap_or(None),
                upload_bps: parse_rate(&state.config.limits.upload).unwrap_or(None),
            };
            if let Some(d) = down {
                limits.download_bps = d;
            }
            if let Some(u) = up {
                limits.upload_bps = u;
            }
            match backend.set_global_limits(limits).await {
                Ok(()) => state.set_notice(NoticeLevel::Success, "Updated global rate limit"),
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            }
        }
        SlashCommand::LimitAlt { on } => match backend.set_alt_speed(on).await {
            Ok(()) => {
                state.stats.alt_speed = on;
                state.set_notice(
                    NoticeLevel::Success,
                    if on {
                        "Alt speed enabled"
                    } else {
                        "Alt speed disabled"
                    },
                );
            }
            Err(e) => state.set_notice(NoticeLevel::Error, e.message),
        },
        SlashCommand::Filter { text } => {
            state.name_filter = text;
            state.ensure_valid_selection();
            if state.name_filter.is_empty() {
                state.set_notice(NoticeLevel::Info, "Cleared name filter");
            } else {
                state.set_notice(
                    NoticeLevel::Info,
                    format!("Filtering by \"{}\"", state.name_filter),
                );
            }
        }
        SlashCommand::Label {
            selector,
            add,
            label,
        } => match backend.resolve_one(selector).await {
            Ok(id) => {
                let patch = if add {
                    TorrentOptionsPatch {
                        add_labels: vec![label.clone()],
                        ..Default::default()
                    }
                } else {
                    TorrentOptionsPatch {
                        remove_labels: vec![label.clone()],
                        ..Default::default()
                    }
                };
                match backend.set_options(id, patch).await {
                    Ok(()) => state.set_notice(
                        NoticeLevel::Success,
                        format!("Updated label \"{label}\" on #{id}"),
                    ),
                    Err(e) => state.set_notice(NoticeLevel::Error, e.message),
                }
            }
            Err(e) => state.set_notice(NoticeLevel::Error, e.message),
        },
        SlashCommand::Config { key, value } => match (key, value) {
            (None, _) => {
                state.dialog = Some(ActiveDialog::ConfigOverlay { scroll: 0 });
            }
            (Some(k), None) => match state.config.get_key_json(&k) {
                Ok(v) => state.set_notice(NoticeLevel::Info, format!("{k} = {v}")),
                Err(e) => state.set_notice(NoticeLevel::Error, e.to_string()),
            },
            (Some(k), Some(v)) => match backend.config_set(&k, &v, &paths.config_file).await {
                Ok(restart_req) => {
                    if let Ok(loaded) = Config::load(&paths.config_file) {
                        state.config = loaded.config;
                    }
                    let msg = if restart_req {
                        format!("Set {k} = {v} (restart required)")
                    } else {
                        format!("Set {k} = {v}")
                    };
                    state.set_notice(NoticeLevel::Success, msg);
                }
                Err(e) => state.set_notice(NoticeLevel::Error, e.message),
            },
        },
        SlashCommand::WebUi => {
            state.dialog = Some(ActiveDialog::WebUiOverlay);
        }
        SlashCommand::Theme { name } => {
            state.theme = Theme::from_config(&name, &state.config.tui.color);
            let _ = set_config_key(&paths.config_file, "tui.theme", &format!("\"{name}\""));
            state.set_notice(
                NoticeLevel::Success,
                format!("Switched theme to {}", state.theme.name),
            );
        }
        SlashCommand::Help { command } => {
            state.dialog = Some(ActiveDialog::HelpOverlay {
                scroll: 0,
                filter: command,
            });
        }
        SlashCommand::Quit { stop_daemon } => {
            if stop_daemon {
                state.dialog = Some(ActiveDialog::ConfirmQuitStop { yes: false });
            } else {
                state.should_quit = true;
            }
        }
        SlashCommand::DeferredM3 { name } => {
            state.set_notice(
                NoticeLevel::Info,
                format!("/{name} interactive module arrives in Milestone 3"),
            );
        }
    }
}

async fn handle_dialog_key(
    key: KeyEvent,
    state: &mut TuiState,
    backend: &mut Backend,
    _paths: &AppPaths,
) {
    let Some(mut dialog) = state.dialog.take() else {
        return;
    };

    match &mut dialog {
        ActiveDialog::ConfirmRemove {
            ids, selected_btn, ..
        } => match key.code {
            KeyCode::Esc => return,
            KeyCode::Left | KeyCode::Char('h') => {
                *selected_btn = (*selected_btn + 2) % 3;
            }
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Tab => {
                *selected_btn = (*selected_btn + 1) % 3;
            }
            KeyCode::Enter => {
                if *selected_btn == 2 {
                    return;
                }
                let delete_files = *selected_btn == 1;
                match backend
                    .remove(SelectorDto::Many(ids.clone()), delete_files)
                    .await
                {
                    Ok(res) => {
                        state.marked.clear();
                        state.set_notice(
                            NoticeLevel::Success,
                            format!("Removed {} torrent(s)", res.succeeded.len()),
                        );
                    }
                    Err(e) => state.set_notice(NoticeLevel::Error, e.message),
                }
                return;
            }
            _ => {}
        },
        ActiveDialog::ConfirmRecheck { ids, yes } => match key.code {
            KeyCode::Esc => return,
            KeyCode::Left | KeyCode::Right | KeyCode::Tab => *yes = !*yes,
            KeyCode::Enter => {
                if *yes {
                    match backend.recheck(SelectorDto::Many(ids.clone())).await {
                        Ok(res) => state.set_notice(
                            NoticeLevel::Success,
                            format!("Rechecked {} torrent(s)", res.succeeded.len()),
                        ),
                        Err(e) => state.set_notice(NoticeLevel::Error, e.message),
                    }
                }
                return;
            }
            _ => {}
        },
        ActiveDialog::ConfirmQuitStop { yes } => match key.code {
            KeyCode::Esc => return,
            KeyCode::Left | KeyCode::Right | KeyCode::Tab => *yes = !*yes,
            KeyCode::Enter => {
                if *yes {
                    state.stop_daemon_on_quit = true;
                    state.should_quit = true;
                }
                return;
            }
            _ => {}
        },
        ActiveDialog::ConfirmMultiPaste { sources, yes } => match key.code {
            KeyCode::Esc => return,
            KeyCode::Left | KeyCode::Right | KeyCode::Tab => *yes = !*yes,
            KeyCode::Enter => {
                if *yes {
                    let mut ok_count = 0usize;
                    for src in sources {
                        let dto = if src.starts_with("magnet:") {
                            TorrentSourceDto::Magnet(src.clone())
                        } else if src.starts_with("http://") || src.starts_with("https://") {
                            TorrentSourceDto::Url(src.clone())
                        } else {
                            TorrentSourceDto::File(bark_core::paths::expand_tilde(src))
                        };
                        if backend.add(dto, AddOptionsDto::default()).await.is_ok() {
                            ok_count += 1;
                        }
                    }
                    state.set_notice(NoticeLevel::Success, format!("Added {ok_count} torrent(s)"));
                }
                return;
            }
            _ => {}
        },
        ActiveDialog::FilterPopup {
            selected_state,
            selected_label,
            column,
            labels,
        } => match key.code {
            KeyCode::Esc => return,
            KeyCode::Tab | KeyCode::Left | KeyCode::Right => *column = 1 - *column,
            KeyCode::Up | KeyCode::Char('k') => {
                if *column == 0 {
                    *selected_state = selected_state.saturating_sub(1);
                } else {
                    *selected_label = selected_label.saturating_sub(1);
                }
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if *column == 0 && *selected_state < 8 {
                    *selected_state += 1;
                } else if *column == 1 && *selected_label < labels.len() {
                    *selected_label += 1;
                }
            }
            KeyCode::Enter => {
                const MAP: [Option<TorrentState>; 9] = [
                    None,
                    Some(TorrentState::Downloading),
                    Some(TorrentState::Seeding),
                    Some(TorrentState::Paused),
                    Some(TorrentState::Queued),
                    Some(TorrentState::Checking),
                    Some(TorrentState::FetchingMetadata),
                    Some(TorrentState::Completed),
                    Some(TorrentState::Error),
                ];
                state.state_filter = MAP[*selected_state];
                state.label_filter = if *selected_label == 0 {
                    None
                } else {
                    labels.get(*selected_label - 1).cloned()
                };
                state.ensure_valid_selection();
                return;
            }
            _ => {}
        },
        ActiveDialog::LimitPrompt {
            id,
            down_input,
            up_input,
            field,
            ..
        } => match key.code {
            KeyCode::Esc => return,
            KeyCode::Tab | KeyCode::Up | KeyCode::Down => *field = 1 - *field,
            KeyCode::Backspace => {
                let target = if *field == 0 { down_input } else { up_input };
                target.pop();
            }
            KeyCode::Char(c) => {
                let target = if *field == 0 { down_input } else { up_input };
                target.push(c);
            }
            KeyCode::Enter => {
                let dl = match parse_rate(down_input) {
                    Ok(v) => v,
                    Err(e) => {
                        state.set_notice(NoticeLevel::Error, e.to_string());
                        return;
                    }
                };
                let ul = match parse_rate(up_input) {
                    Ok(v) => v,
                    Err(e) => {
                        state.set_notice(NoticeLevel::Error, e.to_string());
                        return;
                    }
                };
                match backend
                    .set_options(
                        *id,
                        TorrentOptionsPatch {
                            limits: Some(RateLimits {
                                download_bps: dl,
                                upload_bps: ul,
                            }),
                            ..Default::default()
                        },
                    )
                    .await
                {
                    Ok(()) => {
                        state.set_notice(NoticeLevel::Success, format!("Updated limits for #{id}"))
                    }
                    Err(e) => state.set_notice(NoticeLevel::Error, e.message),
                }
                return;
            }
            _ => {}
        },
        ActiveDialog::AddFileSelect {
            id,
            files,
            selected,
            cursor,
            ..
        } => match key.code {
            KeyCode::Esc => return,
            KeyCode::Up | KeyCode::Char('k') => *cursor = cursor.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') => {
                if *cursor + 1 < files.len() {
                    *cursor += 1;
                }
            }
            KeyCode::Char(' ') => {
                if let Some(f) = files.get(*cursor) {
                    if !selected.remove(&f.index) {
                        selected.insert(f.index);
                    }
                }
            }
            KeyCode::Enter => {
                if !files.is_empty() {
                    let changes: Vec<FileChange> = files
                        .iter()
                        .map(|f| FileChange {
                            index: f.index,
                            priority: if selected.contains(&f.index) {
                                FilePriority::Normal
                            } else {
                                FilePriority::Skip
                            },
                        })
                        .collect();
                    let _ = backend.set_files(*id, changes).await;
                }
                return;
            }
            _ => {}
        },
        ActiveDialog::HelpOverlay { scroll, .. } | ActiveDialog::ConfigOverlay { scroll } => {
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return,
                KeyCode::Up | KeyCode::Char('k') => *scroll = scroll.saturating_sub(1),
                KeyCode::Down | KeyCode::Char('j') => *scroll = scroll.saturating_add(1),
                KeyCode::PageUp => *scroll = scroll.saturating_sub(10),
                KeyCode::PageDown => *scroll = scroll.saturating_add(10),
                _ => {}
            }
        }
        ActiveDialog::WebUiOverlay => {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q')) {
                return;
            }
        }
    }

    state.dialog = Some(dialog);
}

async fn handle_mouse_event(
    mouse: MouseEvent,
    state: &mut TuiState,
    hits: &UiHitRegions,
    backend: &mut Backend,
) {
    if state.dialog.is_some() {
        return;
    }

    match mouse.kind {
        MouseEventKind::ScrollUp => state.move_selection(-1),
        MouseEventKind::ScrollDown => state.move_selection(1),
        MouseEventKind::Down(MouseButton::Left) => {
            // Check prompt click
            if let Some(pa) = hits.prompt_area {
                if mouse.column >= pa.x
                    && mouse.column < pa.x + pa.width
                    && mouse.row >= pa.y
                    && mouse.row < pa.y + pa.height
                {
                    state.focus = Focus::Prompt;
                    return;
                }
            }
            // Check details tab click (§13.11)
            if let Some(ta) = hits.details_tabs_area {
                if mouse.row == ta.y {
                    for &(x0, x1, tab) in &hits.tab_bounds {
                        if mouse.column >= x0 && mouse.column < x1 {
                            state.details_tab = tab;
                            state.focus = Focus::Details;
                            return;
                        }
                    }
                }
            }
            // Check header click for sorting (§13.11)
            if hits.list_header_y == Some(mouse.row) {
                for &(x0, x1, field) in &hits.header_columns {
                    if mouse.column >= x0 && mouse.column < x1 {
                        if state.sort_field == field {
                            state.toggle_sort_dir();
                        } else {
                            state.sort_field = field;
                        }
                        return;
                    }
                }
            }
            // Check row click / double click (§13.11)
            for &(row_y, id) in &hits.list_rows {
                if mouse.row == row_y {
                    state.focus = Focus::List;
                    state.selected_id = Some(id);
                    let now = Instant::now();
                    let is_double = state.last_click.is_some_and(|(prev_id, ts)| {
                        prev_id == id && now.duration_since(ts) < Duration::from_millis(450)
                    });
                    state.last_click = Some((id, now));
                    if is_double {
                        state.details_open = !state.details_open;
                    }
                    if state.details_open {
                        refresh_details(id, state, backend).await;
                    }
                    return;
                }
            }
        }
        _ => {}
    }
}

async fn refresh_details(id: TorrentId, state: &mut TuiState, backend: &mut Backend) {
    if let Ok(d) = backend.get(id).await {
        state.details = Some(d);
    }
}
