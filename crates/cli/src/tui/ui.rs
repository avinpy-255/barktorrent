//! Ratatui rendering for all TUI screens, responsive breakpoints (`§13.2`),
//! virtualized torrent table (`NFR-07`), details tabs (`§13.4`), prompt, and dialogs.

use bark_core::{format_bytes, format_eta, format_rate, UnitSystem};
use bark_proto::{FilePriority, NoticeLevel, SortDir, SortField, TorrentId, TorrentState};
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, Wrap};
use ratatui::Frame;
use tui_textarea::TextArea;

use crate::output::middle_ellipsis;
use crate::tui::slash::{inline_hint, SLASH_HELP};
use crate::tui::splash::render_banner;
use crate::tui::state::{ActiveDialog, DetailsTab, Focus, TuiState};
use crate::tui::theme::{render_progress_bar, state_badge};

/// Screen regions recorded each frame for mouse interaction (`§13.11`).
#[derive(Debug, Clone, Default)]
pub struct UiHitRegions {
    pub list_area: Option<Rect>,
    pub list_header_y: Option<u16>,
    pub list_rows: Vec<(u16, TorrentId)>,
    pub header_columns: Vec<(u16, u16, SortField)>,
    pub details_tabs_area: Option<Rect>,
    pub tab_bounds: Vec<(u16, u16, DetailsTab)>,
    pub prompt_area: Option<Rect>,
}

/// Renders one complete TUI frame into `frame`.
pub fn render(
    frame: &mut Frame<'_>,
    state: &mut TuiState,
    textarea: &TextArea<'_>,
) -> UiHitRegions {
    let area = frame.area();
    let mut hits = UiHitRegions::default();
    if area.width == 0 || area.height == 0 {
        return hits;
    }

    let is_compact = area.width < 60 || area.height < 15;
    let show_banner = !is_compact && !state.banner_collapsed && area.height >= 30;
    let banner_height = if show_banner { 5 } else { 0 };

    let input_lines = textarea.lines().len().clamp(1, 5) as u16;
    let prompt_height =
        if is_compact { 1 } else { input_lines + 1 }.min(area.height.saturating_sub(2).max(1));
    let notice_height = u16::from(!is_compact || state.notice.is_some());
    let status_height = 1u16;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(banner_height),
            Constraint::Min(3),
            Constraint::Length(notice_height),
            Constraint::Length(prompt_height),
            Constraint::Length(status_height),
        ])
        .split(area);

    if show_banner {
        let dl = state.config.resolved_download_dir();
        render_banner(frame, chunks[0], &state.theme, &dl);
    }

    let main_area = chunks[1];
    if state.details_open && !is_compact {
        let (list_area, details_area) = if area.width >= 140 {
            let split = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
                .split(main_area);
            (split[0], split[1])
        } else {
            let split = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(main_area);
            (split[0], split[1])
        };
        render_torrent_list(frame, list_area, state, is_compact, &mut hits);
        render_details_panel(frame, details_area, state, &mut hits);
    } else {
        render_torrent_list(frame, main_area, state, is_compact, &mut hits);
    }

    if notice_height > 0 {
        render_notice_line(frame, chunks[2], state, is_compact);
    }

    hits.prompt_area = Some(chunks[3]);
    render_prompt(frame, chunks[3], state, textarea, is_compact);
    render_status_bar(frame, chunks[4], state, is_compact);

    if let Some(ref popup) = state.completion {
        if !popup.items.is_empty() && state.focus == Focus::Prompt && chunks[3].y >= 3 {
            render_completion_popup(frame, chunks[3], state, popup);
        }
    }

    if let Some(ref dialog) = state.dialog {
        render_dialog(frame, area, state, dialog);
    }

    hits
}

fn render_torrent_list(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TuiState,
    is_compact: bool,
    hits: &mut UiHitRegions,
) {
    hits.list_area = Some(area);
    let title = if state.reconnecting {
        " Torrents — Disconnected from daemon (reconnecting…) "
    } else {
        " Torrents "
    };

    let border_style = if state.reconnecting {
        state.theme.warning_style()
    } else if state.focus == Focus::List {
        state.theme.accent_style()
    } else {
        state.theme.border_style()
    };

    let block = Block::default()
        .title(title)
        .borders(if is_compact {
            Borders::TOP
        } else {
            Borders::ALL
        })
        .border_style(border_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height == 0 || inner.width == 0 {
        return;
    }

    let visible = state.visible_indices();
    if visible.is_empty() {
        let msg = if state.torrents.is_empty() {
            "No torrents yet. Paste a magnet link or type /add <file>"
        } else {
            "No torrents match current filter (/list to clear)"
        };
        let top = inner.height / 2;
        let p_area = Rect::new(inner.x, inner.y + top, inner.width, 1);
        frame.render_widget(
            Paragraph::new(Span::styled(msg, state.theme.muted_style()))
                .alignment(Alignment::Center),
            p_area,
        );
        return;
    }

    let header_rows = u16::from(!is_compact);
    let body_height = inner.height.saturating_sub(header_rows) as usize;
    if body_height == 0 {
        return;
    }

    let sel_pos = state
        .selected_id
        .and_then(|sid| {
            visible
                .iter()
                .position(|&idx| state.torrents[idx].id == sid)
        })
        .unwrap_or(0);
    if sel_pos < state.scroll_offset {
        state.scroll_offset = sel_pos;
    } else if sel_pos >= state.scroll_offset + body_height {
        state.scroll_offset = sel_pos + 1 - body_height;
    }
    let start = state.scroll_offset.min(visible.len().saturating_sub(1));
    let end = (start + body_height).min(visible.len());

    let units = state.config.unit_system();
    let unicode = state.theme.unicode;

    if is_compact {
        let rows: Vec<Row<'_>> = visible[start..end]
            .iter()
            .enumerate()
            .map(|(rel_i, &idx)| {
                let t = &state.torrents[idx];
                hits.list_rows.push((inner.y + rel_i as u16, t.id));
                let is_sel = state.selected_id == Some(t.id);
                let marker = if is_sel { ">" } else { " " };
                let name_w = inner.width.saturating_sub(8).max(6) as usize;
                let name = middle_ellipsis(&t.name, name_w);
                let pct = format!("{:>3}%", (t.progress * 100.0).round() as u8);
                let row_style = if state.reconnecting {
                    state.theme.muted_style()
                } else if is_sel {
                    state.theme.highlight_style()
                } else {
                    state.theme.text_style()
                };
                Row::new(vec![Cell::from(marker), Cell::from(name), Cell::from(pct)])
                    .style(row_style)
            })
            .collect();

        let table = Table::new(
            rows,
            [
                Constraint::Length(1),
                Constraint::Min(6),
                Constraint::Length(4),
            ],
        )
        .column_spacing(1);
        frame.render_widget(table, inner);
        return;
    }

    hits.list_header_y = Some(inner.y);
    let widths = column_widths_for_width(inner.width);
    record_header_hits(inner.x, inner.width, state.sort_field, state.sort_dir, hits);

    let header = build_header_row(inner.width, state, unicode);
    let rows: Vec<Row<'_>> = visible[start..end]
        .iter()
        .enumerate()
        .map(|(rel_i, &idx)| {
            let t = &state.torrents[idx];
            hits.list_rows
                .push((inner.y + header_rows + rel_i as u16, t.id));
            let is_sel = state.selected_id == Some(t.id);
            let is_marked = state.marked.contains(&t.id);
            build_torrent_row(t, inner.width, is_sel, is_marked, state, units, unicode)
        })
        .collect();

    let table = Table::new(rows, widths).header(header).column_spacing(1);
    frame.render_widget(table, inner);
}

fn column_widths_for_width(width: u16) -> Vec<Constraint> {
    if width >= 118 {
        vec![
            Constraint::Length(2),  // marker
            Constraint::Length(4),  // ID
            Constraint::Min(18),    // Name
            Constraint::Length(8),  // State
            Constraint::Length(12), // Bar
            Constraint::Length(4),  // %
            Constraint::Length(9),  // Size
            Constraint::Length(10), // Down
            Constraint::Length(10), // Up
            Constraint::Length(6),  // ETA
            Constraint::Length(5),  // Peers
            Constraint::Length(5),  // Ratio
            Constraint::Length(10), // Label
        ]
    } else if width >= 78 {
        // 80..119 cols: hide size, peers, label (§13.2)
        vec![
            Constraint::Length(2),  // marker
            Constraint::Length(4),  // ID
            Constraint::Min(13),    // Name
            Constraint::Length(8),  // State
            Constraint::Length(10), // Bar
            Constraint::Length(4),  // %
            Constraint::Length(10), // Down
            Constraint::Length(10), // Up
            Constraint::Length(6),  // ETA
            Constraint::Length(5),  // Ratio
        ]
    } else {
        // 60..79 cols: Name, short bar (6 cells), %, Down, ETA (§13.2)
        vec![
            Constraint::Length(2),  // marker
            Constraint::Min(11),    // Name
            Constraint::Length(6),  // Bar
            Constraint::Length(4),  // %
            Constraint::Length(10), // Down
            Constraint::Length(6),  // ETA
        ]
    }
}

fn record_header_hits(
    start_x: u16,
    width: u16,
    _field: SortField,
    _dir: SortDir,
    hits: &mut UiHitRegions,
) {
    if width >= 118 {
        let name_end = start_x + width.saturating_sub(80);
        hits.header_columns
            .push((start_x + 3, start_x + 7, SortField::Id));
        hits.header_columns
            .push((start_x + 8, name_end, SortField::Name));
    } else if width >= 78 {
        hits.header_columns
            .push((start_x + 3, start_x + 7, SortField::Id));
        hits.header_columns.push((
            start_x + 8,
            start_x + width.saturating_sub(50),
            SortField::Name,
        ));
    }
}

fn sort_label(
    label: &str,
    field: SortField,
    active: SortField,
    dir: SortDir,
    unicode: bool,
) -> String {
    if field != active {
        return label.to_owned();
    }
    let arrow = match (dir, unicode) {
        (SortDir::Asc, true) => "▲",
        (SortDir::Desc, true) => "▼",
        (SortDir::Asc, false) => "^",
        (SortDir::Desc, false) => "v",
    };
    format!("{label}{arrow}")
}

fn build_header_row(width: u16, state: &TuiState, unicode: bool) -> Row<'static> {
    let f = state.sort_field;
    let d = state.sort_dir;
    let style = state.theme.soft_style().add_modifier(Modifier::BOLD);

    if width >= 118 {
        Row::new(vec![
            Cell::from(" "),
            Cell::from(sort_label("ID", SortField::Id, f, d, unicode)),
            Cell::from(sort_label("Name", SortField::Name, f, d, unicode)),
            Cell::from(sort_label("State", SortField::State, f, d, unicode)),
            Cell::from("Progress"),
            Cell::from(sort_label("%", SortField::Progress, f, d, unicode)),
            Cell::from(sort_label("Size", SortField::Size, f, d, unicode)),
            Cell::from(sort_label("Down", SortField::DownRate, f, d, unicode)),
            Cell::from(sort_label("Up", SortField::UpRate, f, d, unicode)),
            Cell::from("ETA"),
            Cell::from("Peers"),
            Cell::from(sort_label("Ratio", SortField::Ratio, f, d, unicode)),
            Cell::from("Label"),
        ])
        .style(style)
    } else if width >= 78 {
        Row::new(vec![
            Cell::from(" "),
            Cell::from(sort_label("ID", SortField::Id, f, d, unicode)),
            Cell::from(sort_label("Name", SortField::Name, f, d, unicode)),
            Cell::from(sort_label("State", SortField::State, f, d, unicode)),
            Cell::from("Progress"),
            Cell::from(sort_label("%", SortField::Progress, f, d, unicode)),
            Cell::from(sort_label("Down", SortField::DownRate, f, d, unicode)),
            Cell::from(sort_label("Up", SortField::UpRate, f, d, unicode)),
            Cell::from("ETA"),
            Cell::from(sort_label("Ratio", SortField::Ratio, f, d, unicode)),
        ])
        .style(style)
    } else {
        Row::new(vec![
            Cell::from(" "),
            Cell::from(sort_label("Name", SortField::Name, f, d, unicode)),
            Cell::from("Bar"),
            Cell::from("%"),
            Cell::from("Down"),
            Cell::from("ETA"),
        ])
        .style(style)
    }
}

fn build_torrent_row(
    t: &bark_proto::TorrentSummary,
    width: u16,
    is_sel: bool,
    is_marked: bool,
    state: &TuiState,
    units: UnitSystem,
    unicode: bool,
) -> Row<'static> {
    let sel_ch = match (is_sel, is_marked, unicode) {
        (true, true, true) => "▶*",
        (true, true, false) => ">*",
        (true, false, true) => "▶ ",
        (true, false, false) => "> ",
        (false, true, _) => " *",
        (false, false, _) => "  ",
    };

    let (sym, st_lbl) = state_badge(t.state, unicode, state.spinner_tick);
    let st_text = format!("{sym} {st_lbl}");
    let pct_text = format!("{:>3}%", (t.progress * 100.0).round() as u8);
    let down_text = if t.down_rate > 0 {
        format_rate(t.down_rate, units)
    } else {
        "-".to_owned()
    };
    let up_text = if t.up_rate > 0 {
        format_rate(t.up_rate, units)
    } else {
        "-".to_owned()
    };
    let eta_text = format_eta(t.eta);

    let row_style = if state.reconnecting {
        state.theme.muted_style()
    } else if is_sel {
        state.theme.highlight_style()
    } else if t.state == TorrentState::Error {
        state.theme.error_style()
    } else if t.state == TorrentState::Paused {
        state.theme.muted_style()
    } else {
        state.theme.text_style()
    };

    if width >= 118 {
        let name_max = width.saturating_sub(103).max(12) as usize;
        let bar = render_progress_bar(t.progress, 12, unicode);
        let size = format_bytes(t.size, units);
        let peers = format!("{}/{}", t.peers, t.seeds);
        let ratio = format!("{:.2}", t.ratio);
        let label = t.labels.join(",");
        Row::new(vec![
            Cell::from(sel_ch),
            Cell::from(format!("{:>3}", t.id)),
            Cell::from(middle_ellipsis(&t.name, name_max)),
            Cell::from(st_text),
            Cell::from(bar),
            Cell::from(pct_text),
            Cell::from(size),
            Cell::from(down_text),
            Cell::from(up_text),
            Cell::from(eta_text),
            Cell::from(peers),
            Cell::from(ratio),
            Cell::from(middle_ellipsis(&label, 10)),
        ])
        .style(row_style)
    } else if width >= 78 {
        let name_max = width.saturating_sub(66).max(10) as usize;
        let bar = render_progress_bar(t.progress, 10, unicode);
        let ratio = format!("{:.2}", t.ratio);
        Row::new(vec![
            Cell::from(sel_ch),
            Cell::from(format!("{:>3}", t.id)),
            Cell::from(middle_ellipsis(&t.name, name_max)),
            Cell::from(st_text),
            Cell::from(bar),
            Cell::from(pct_text),
            Cell::from(down_text),
            Cell::from(up_text),
            Cell::from(eta_text),
            Cell::from(ratio),
        ])
        .style(row_style)
    } else {
        let name_max = width.saturating_sub(33).max(8) as usize;
        let bar = render_progress_bar(t.progress, 6, unicode);
        Row::new(vec![
            Cell::from(sel_ch),
            Cell::from(middle_ellipsis(&t.name, name_max)),
            Cell::from(bar),
            Cell::from(pct_text),
            Cell::from(down_text),
            Cell::from(eta_text),
        ])
        .style(row_style)
    }
}

fn render_details_panel(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    hits: &mut UiHitRegions,
) {
    let border_style = if state.focus == Focus::Details {
        state.theme.accent_style()
    } else {
        state.theme.border_style()
    };

    let title = match (&state.details, state.selected_torrent()) {
        (Some(d), _) => format!(" Details: #{} {} ", d.id, middle_ellipsis(&d.name, 28)),
        (None, Some(s)) => format!(" Details: #{} {} ", s.id, middle_ellipsis(&s.name, 28)),
        (None, None) => " Details ".to_owned(),
    };

    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(border_style);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height < 2 || inner.width < 10 {
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(1), Constraint::Min(1)])
        .split(inner);

    // Tab header (§13.4)
    hits.details_tabs_area = Some(chunks[0]);
    let tabs = [
        DetailsTab::Files,
        DetailsTab::Peers,
        DetailsTab::Trackers,
        DetailsTab::Info,
    ];
    let mut tab_spans = Vec::new();
    let mut cur_x = chunks[0].x;
    for (idx, tab) in tabs.iter().enumerate() {
        let label = format!(" [{}] {} ", idx + 1, tab.title());
        let w = label.len() as u16;
        hits.tab_bounds.push((cur_x, cur_x + w, *tab));
        cur_x += w + 1;
        let st = if *tab == state.details_tab {
            state.theme.highlight_style()
        } else {
            state.theme.soft_style()
        };
        tab_spans.push(Span::styled(label, st));
        tab_spans.push(Span::raw(" "));
    }
    frame.render_widget(Paragraph::new(Line::from(tab_spans)), chunks[0]);

    let Some(ref d) = state.details else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Loading torrent details…",
                state.theme.muted_style(),
            )),
            chunks[1],
        );
        return;
    };

    let units = state.config.unit_system();
    match state.details_tab {
        DetailsTab::Files => {
            if d.files.is_empty() {
                frame.render_widget(
                    Paragraph::new(Span::styled("Metadata pending…", state.theme.muted_style())),
                    chunks[1],
                );
                return;
            }
            let lines: Vec<Line<'_>> = d
                .files
                .iter()
                .enumerate()
                .skip(state.details_scroll as usize)
                .take(chunks[1].height as usize)
                .map(|(idx, f)| {
                    let mark = if f.priority == FilePriority::Skip {
                        "[ ]"
                    } else {
                        "[x]"
                    };
                    let prio = match f.priority {
                        FilePriority::Skip => "skip",
                        FilePriority::Low => "low",
                        FilePriority::Normal => "norm",
                        FilePriority::High => "high",
                    };
                    let sel_mark =
                        if idx == state.details_file_cursor && state.focus == Focus::Details {
                            ">"
                        } else {
                            " "
                        };
                    let style = if idx == state.details_file_cursor && state.focus == Focus::Details
                    {
                        state.theme.highlight_style()
                    } else {
                        state.theme.text_style()
                    };
                    let path_w = chunks[1].width.saturating_sub(26).max(8) as usize;
                    Line::from(Span::styled(
                        format!(
                            "{sel_mark}{mark} {:<4} {:>8} {:>3}% {}",
                            prio,
                            format_bytes(f.size, units),
                            (f.progress * 100.0).round() as u8,
                            middle_ellipsis(&f.path, path_w)
                        ),
                        style,
                    ))
                })
                .collect();
            frame.render_widget(Paragraph::new(lines), chunks[1]);
        }
        DetailsTab::Peers => {
            let mut peers = d.peers.clone();
            peers.sort_by_key(|a| std::cmp::Reverse(a.down_rate));
            if peers.is_empty() {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        "No connected peers",
                        state.theme.muted_style(),
                    )),
                    chunks[1],
                );
                return;
            }
            let lines: Vec<Line<'_>> = peers
                .iter()
                .skip(state.details_scroll as usize)
                .take(chunks[1].height as usize)
                .map(|p| {
                    Line::from(format!(
                        "{:<22} {:<12} {:>3}%  ↓{:>8} ↑{:>8} {}",
                        middle_ellipsis(&p.addr, 22),
                        middle_ellipsis(p.client.as_deref().unwrap_or("-"), 12),
                        (p.progress * 100.0).round() as u8,
                        format_rate(p.down_rate, units),
                        format_rate(p.up_rate, units),
                        p.source
                    ))
                })
                .collect();
            frame.render_widget(Paragraph::new(lines), chunks[1]);
        }
        DetailsTab::Trackers => {
            if d.trackers.is_empty() {
                frame.render_widget(
                    Paragraph::new(Span::styled(
                        "No trackers (DHT/PEX)",
                        state.theme.muted_style(),
                    )),
                    chunks[1],
                );
                return;
            }
            let lines: Vec<Line<'_>> = d
                .trackers
                .iter()
                .skip(state.details_scroll as usize)
                .take(chunks[1].height as usize)
                .map(|tr| {
                    let msg = tr.message.as_deref().unwrap_or("");
                    Line::from(format!(
                        "[{}] {} (S:{} L:{}) {}",
                        tr.status,
                        tr.url,
                        tr.seeders.map_or("-".to_owned(), |v| v.to_string()),
                        tr.leechers.map_or("-".to_owned(), |v| v.to_string()),
                        msg
                    ))
                })
                .collect();
            frame.render_widget(Paragraph::new(lines), chunks[1]);
        }
        DetailsTab::Info => {
            let mut lines = vec![
                Line::from(vec![
                    Span::styled("Hash: ", state.theme.soft_style()),
                    Span::raw(format!("{}  (press c to copy)", d.info_hash)),
                ]),
                Line::from(vec![
                    Span::styled("Magnet: ", state.theme.soft_style()),
                    Span::raw(format!(
                        "{}  (press m to copy)",
                        middle_ellipsis(&d.magnet, 34)
                    )),
                ]),
                Line::from(vec![
                    Span::styled("Save: ", state.theme.soft_style()),
                    Span::raw(d.save_path.display().to_string()),
                ]),
                Line::from(format!(
                    "Size: {}  Pieces: {} x {}  Private: {}",
                    format_bytes(d.size, units),
                    d.pieces,
                    format_bytes(d.piece_size, units),
                    if d.private { "yes" } else { "no" }
                )),
                Line::from(format!("Added: {}  Ratio: {:.2}", d.added_at, d.ratio)),
            ];
            if let Some(ref c) = d.completed_at {
                lines.push(Line::from(format!("Completed: {c}")));
            }
            if let Some(ref cb) = d.created_by {
                lines.push(Line::from(format!("Created by: {cb}")));
            }
            if let Some(ref comment) = d.comment {
                lines.push(Line::from(format!("Comment: {comment}")));
            }
            frame.render_widget(
                Paragraph::new(lines)
                    .wrap(Wrap { trim: false })
                    .scroll((state.details_scroll, 0)),
                chunks[1],
            );
        }
    }
}

fn render_notice_line(frame: &mut Frame<'_>, area: Rect, state: &TuiState, is_compact: bool) {
    if is_compact && state.notice.is_none() {
        return;
    }
    if let Some(ref n) = state.notice {
        let (sym, st) = match (n.level, state.theme.unicode) {
            (NoticeLevel::Success, true) => ("✔", state.theme.success_style()),
            (NoticeLevel::Success, false) => ("[ok]", state.theme.success_style()),
            (NoticeLevel::Error, true) => ("✖", state.theme.error_style()),
            (NoticeLevel::Error, false) => ("[err]", state.theme.error_style()),
            (NoticeLevel::Warning, true) => ("⚠", state.theme.warning_style()),
            (NoticeLevel::Warning, false) => ("[!]", state.theme.warning_style()),
            (NoticeLevel::Info, true) => ("ℹ", state.theme.accent_style()),
            (NoticeLevel::Info, false) => ("[i]", state.theme.accent_style()),
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(format!("{sym} "), st),
                Span::styled(n.text.as_str(), st),
            ])),
            area,
        );
        return;
    }

    if area.width < 60 {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Terminal <60x15: compact mode (enlarge for full UI)",
                state.theme.warning_style(),
            )),
            area,
        );
        return;
    }

    // Show active filters or subtle shortcut hint.
    let mut parts = Vec::new();
    if let Some(st) = state.state_filter {
        parts.push(format!("state:{st:?}").to_ascii_lowercase());
    }
    if let Some(ref lbl) = state.label_filter {
        parts.push(format!("label:{lbl}"));
    }
    if !state.name_filter.is_empty() {
        parts.push(format!("filter:\"{}\"", state.name_filter));
    }
    if !parts.is_empty() {
        frame.render_widget(
            Paragraph::new(Span::styled(
                format!("Filters: {} (/list to clear)", parts.join("  ")),
                state.theme.accent_style(),
            )),
            area,
        );
    }
}

fn render_prompt(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TuiState,
    textarea: &TextArea<'_>,
    is_compact: bool,
) {
    let prompt_area = if is_compact {
        area
    } else {
        let block =
            Block::default()
                .borders(Borders::TOP)
                .border_style(if state.focus == Focus::Prompt {
                    state.theme.accent_style()
                } else {
                    state.theme.border_style()
                });
        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    };
    if prompt_area.width < 4 || prompt_area.height == 0 {
        return;
    }

    if let Some(ref q) = state.reverse_search {
        let matched = state
            .history
            .search_reverse(q)
            .unwrap_or("(no matching history entry)");
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("(reverse-i-search)`", state.theme.accent_style()),
                Span::raw(q.as_str()),
                Span::styled("`: ", state.theme.accent_style()),
                Span::styled(matched, state.theme.soft_style()),
            ])),
            prompt_area,
        );
        return;
    }

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(2), Constraint::Min(1)])
        .split(prompt_area);
    let prefix_style = if state.focus == Focus::Prompt {
        state.theme.accent_style()
    } else {
        state.theme.muted_style()
    };
    frame.render_widget(Paragraph::new(Span::styled("> ", prefix_style)), cols[0]);

    let raw_line = textarea.lines().first().map(String::as_str).unwrap_or("");
    if raw_line.is_empty() && state.focus != Focus::Prompt {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Type / for commands or paste a magnet/torrent…",
                state.theme.muted_style(),
            )),
            cols[1],
        );
        return;
    }

    frame.render_widget(textarea, cols[1]);

    // Render dim inline hint after short prompt input (§13.5).
    if state.focus == Focus::Prompt && textarea.lines().len() == 1 {
        if let Some(hint) = inline_hint(raw_line) {
            let x = cols[1].x + raw_line.len() as u16;
            if x + 2 < cols[1].x + cols[1].width {
                let rem_w = (cols[1].x + cols[1].width).saturating_sub(x);
                frame.render_widget(
                    Paragraph::new(Span::styled(hint, state.theme.muted_style())),
                    Rect::new(x, cols[1].y, rem_w, 1),
                );
            }
        }
    }
}

fn render_status_bar(frame: &mut Frame<'_>, area: Rect, state: &TuiState, is_compact: bool) {
    let units = state.config.unit_system();
    let sep = if state.theme.unicode { " │ " } else { " | " };
    let down_s = format_rate(state.stats.down_rate, units);
    let up_s = format_rate(state.stats.up_rate, units);
    let alt_s = if state.stats.alt_speed { "on" } else { "off" };
    let sort_s = match state.sort_field {
        SortField::AddedAt => "added",
        SortField::Name => "name",
        SortField::Size => "size",
        SortField::Progress => "%",
        SortField::DownRate => "down",
        SortField::UpRate => "up",
        SortField::Ratio => "ratio",
        SortField::State => "state",
        SortField::Id => "id",
    };
    let dl_sym = if state.theme.unicode { "↓" } else { "D" };
    let ul_sym = if state.theme.unicode { "↑" } else { "U" };

    let text = if is_compact {
        format!(
            "{}t {dl_sym} {down_s} {ul_sym} {up_s} ?help",
            state.torrents.len(),
        )
    } else if area.width < 92 {
        format!(
            "{} torrents{sep}{dl_sym} {down_s}{sep}{ul_sym} {up_s}{sep}{} peers{sep}alt {alt_s}{sep}? help",
            state.torrents.len(),
            state.stats.peers,
        )
    } else {
        format!(
            "{} torrents{sep}{dl_sym} {down_s}{sep}{ul_sym} {up_s}{sep}{} peers{sep}alt {alt_s}{sep}sort:{sort_s}{sep}? help",
            state.torrents.len(),
            state.stats.peers,
        )
    };
    frame.render_widget(
        Paragraph::new(Span::styled(text, state.theme.soft_style())),
        area,
    );
}

fn render_completion_popup(
    frame: &mut Frame<'_>,
    prompt_area: Rect,
    state: &TuiState,
    popup: &crate::tui::state::CompletionPopup,
) {
    let count = popup.items.len().min(8) as u16;
    let h = count + 2;
    let y = prompt_area.y.saturating_sub(h);
    let w = prompt_area.width.min(68);
    let rect = Rect::new(prompt_area.x + 2, y, w.saturating_sub(2), h);
    frame.render_widget(Clear, rect);
    let block = Block::default()
        .title(" Completions ")
        .borders(Borders::ALL)
        .border_style(state.theme.accent_style());
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let lines: Vec<Line<'_>> = popup
        .items
        .iter()
        .take(8)
        .enumerate()
        .map(|(idx, item)| {
            let st = if idx == popup.selected {
                state.theme.highlight_style()
            } else {
                state.theme.text_style()
            };
            Line::from(Span::styled(
                format!("{:<26} {}", middle_ellipsis(&item.display, 26), item.hint),
                st,
            ))
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), inner);
}

fn centered_rect(area: Rect, width_pct: u16, height: u16) -> Rect {
    let w = ((u32::from(area.width) * u32::from(width_pct)) / 100)
        .max(44.min(u32::from(area.width)))
        .min(u32::from(area.width)) as u16;
    let h = height.min(area.height);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height.saturating_sub(h) / 2;
    Rect::new(x, y, w, h)
}

fn render_dialog(frame: &mut Frame<'_>, area: Rect, state: &TuiState, dialog: &ActiveDialog) {
    match dialog {
        ActiveDialog::ConfirmRemove {
            ids,
            names,
            selected_btn,
        } => {
            let rect = centered_rect(area, 64, 9);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Confirm Removal ")
                .borders(Borders::ALL)
                .border_style(state.theme.warning_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);

            let label = if ids.len() == 1 {
                names
                    .first()
                    .cloned()
                    .unwrap_or_else(|| format!("#{}", ids[0]))
            } else {
                format!("{} selected torrents", ids.len())
            };
            let btn = |idx: usize, txt: &str| {
                if idx == *selected_btn {
                    Span::styled(format!(" [{txt}] "), state.theme.highlight_style())
                } else {
                    Span::styled(format!("  {txt}  "), state.theme.text_style())
                }
            };
            let lines = vec![
                Line::from(format!("Remove \"{label}\"?")),
                Line::from(""),
                Line::from(vec![
                    btn(0, "Remove"),
                    Span::raw(" "),
                    btn(1, "Remove and delete files"),
                    Span::raw(" "),
                    btn(2, "Cancel"),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "←/→ select  Enter confirm  Esc cancel",
                    state.theme.muted_style(),
                )),
            ];
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
        }
        ActiveDialog::ConfirmRecheck { ids, yes } => {
            let rect = centered_rect(area, 56, 7);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Confirm Recheck ")
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let lines = vec![
                Line::from(format!("Force piece recheck on {} torrent(s)?", ids.len())),
                Line::from(""),
                Line::from(vec![
                    yes_no_span(*yes, " Recheck ", state),
                    Span::raw("   "),
                    yes_no_span(!*yes, " Cancel ", state),
                ]),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        ActiveDialog::ConfirmQuitStop { yes } => {
            let rect = centered_rect(area, 58, 7);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Stop Background Daemon? ")
                .borders(Borders::ALL)
                .border_style(state.theme.warning_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let lines = vec![
                Line::from("Exit the TUI and STOP the background daemon?"),
                Line::from(""),
                Line::from(vec![
                    yes_no_span(*yes, " Stop & Quit ", state),
                    Span::raw("   "),
                    yes_no_span(!*yes, " Cancel ", state),
                ]),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        ActiveDialog::ConfirmMultiPaste { sources, yes } => {
            let rect = centered_rect(area, 64, 9);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Multi-line Paste ")
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let lines = vec![
                Line::from(format!(
                    "Found {} torrent source(s) in paste:",
                    sources.len()
                )),
                Line::from(Span::styled(
                    middle_ellipsis(sources.first().map(String::as_str).unwrap_or(""), 52),
                    state.theme.muted_style(),
                )),
                Line::from(""),
                Line::from(vec![
                    yes_no_span(*yes, " Add All ", state),
                    Span::raw("   "),
                    yes_no_span(!*yes, " Cancel ", state),
                ]),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        ActiveDialog::FilterPopup {
            selected_state,
            selected_label,
            column,
            labels,
        } => {
            let rect = centered_rect(area, 66, 14);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Filter Torrents (Tab switch column, Enter apply, Esc close) ")
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(inner);

            let states = [
                "All states",
                "Downloading",
                "Seeding",
                "Paused",
                "Queued",
                "Checking",
                "Fetching metadata",
                "Completed",
                "Error",
            ];
            let s_lines: Vec<Line<'_>> = states
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    let st = if *column == 0 && i == *selected_state {
                        state.theme.highlight_style()
                    } else {
                        state.theme.text_style()
                    };
                    Line::from(Span::styled(format!(" {s}"), st))
                })
                .collect();
            frame.render_widget(Paragraph::new(s_lines), cols[0]);

            let mut lbl_opts = vec!["All labels".to_owned()];
            lbl_opts.extend(labels.iter().cloned());
            let l_lines: Vec<Line<'_>> = lbl_opts
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    let st = if *column == 1 && i == *selected_label {
                        state.theme.highlight_style()
                    } else {
                        state.theme.text_style()
                    };
                    Line::from(Span::styled(format!(" {l}"), st))
                })
                .collect();
            frame.render_widget(Paragraph::new(l_lines), cols[1]);
        }
        ActiveDialog::LimitPrompt {
            id,
            name,
            down_input,
            up_input,
            field,
        } => {
            let rect = centered_rect(area, 58, 9);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(format!(" Limits for #{id} "))
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let d_st = if *field == 0 {
                state.theme.highlight_style()
            } else {
                state.theme.text_style()
            };
            let u_st = if *field == 1 {
                state.theme.highlight_style()
            } else {
                state.theme.text_style()
            };
            let lines = vec![
                Line::from(middle_ellipsis(name, 50)),
                Line::from(""),
                Line::from(vec![
                    Span::raw("Download: "),
                    Span::styled(format!(" {down_input} "), d_st),
                ]),
                Line::from(vec![
                    Span::raw("Upload:   "),
                    Span::styled(format!(" {up_input} "), u_st),
                ]),
                Line::from(""),
                Line::from(Span::styled(
                    "Tab switch  Enter apply (e.g. 5M / unlimited)  Esc cancel",
                    state.theme.muted_style(),
                )),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
        ActiveDialog::AddFileSelect {
            name,
            files,
            selected,
            cursor,
            ..
        } => {
            let rect = centered_rect(area, 72, 16);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(format!(
                    " Added: {} — Select Files ",
                    middle_ellipsis(name, 30)
                ))
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let units = state.config.unit_system();
            let mut lines = Vec::new();
            if files.is_empty() {
                lines.push(Line::from(
                    "Metadata is still resolving — press Enter to close.",
                ));
            } else {
                for (i, f) in files
                    .iter()
                    .take(inner.height.saturating_sub(2) as usize)
                    .enumerate()
                {
                    let check = if selected.contains(&f.index) {
                        "[x]"
                    } else {
                        "[ ]"
                    };
                    let st = if i == *cursor {
                        state.theme.highlight_style()
                    } else {
                        state.theme.text_style()
                    };
                    lines.push(Line::from(Span::styled(
                        format!("{check} {:>8} {}", format_bytes(f.size, units), f.path),
                        st,
                    )));
                }
                lines.push(Line::from(Span::styled(
                    "Space toggle  Enter apply & close  Esc close",
                    state.theme.muted_style(),
                )));
            }
            frame.render_widget(Paragraph::new(lines), inner);
        }
        ActiveDialog::HelpOverlay { scroll, filter } => {
            let rect = centered_rect(area, 78, area.height.saturating_sub(4).max(12));
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Bark Torrent Help (Esc close, ↑/↓ scroll) ")
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let mut lines = vec![
                Line::from(Span::styled(
                    "Keyboard Shortcuts (List Mode)",
                    state.theme.accent_style(),
                )),
                Line::from("  ↑/↓, k/j      Move selection       PgUp/PgDn, g/G  Jump"),
                Line::from("  Enter         Toggle details       Space           Mark/unmark"),
                Line::from("  p             Pause/resume         d               Remove dialog"),
                Line::from("  a             Focus /add prompt    r               Recheck"),
                Line::from("  l             Torrent limits       s / S           Sort / reverse"),
                Line::from("  f             Filter popup         t               Toggle alt speed"),
                Line::from("  /             Focus prompt         Ctrl+B          Toggle banner"),
                Line::from("  Ctrl+L        Redraw               q, Ctrl+C       Quit"),
                Line::from(""),
                Line::from(Span::styled("Slash Commands", state.theme.accent_style())),
            ];
            for (cmd, desc) in SLASH_HELP {
                if let Some(ref flt) = filter {
                    if !cmd.contains(flt.as_str()) && !desc.contains(flt.as_str()) {
                        continue;
                    }
                }
                lines.push(Line::from(format!("  {cmd:<12} {desc}")));
            }
            frame.render_widget(Paragraph::new(lines).scroll((*scroll, 0)), inner);
        }
        ActiveDialog::ConfigOverlay { scroll } => {
            let rect = centered_rect(area, 76, area.height.saturating_sub(4).max(12));
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Configuration (/config <key> <val> to edit, Esc close) ")
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let toml_text = toml::to_string_pretty(&state.config.redacted()).unwrap_or_default();
            let lines: Vec<Line<'_>> = toml_text
                .lines()
                .map(|l| Line::from(l.to_owned()))
                .collect();
            frame.render_widget(Paragraph::new(lines).scroll((*scroll, 0)), inner);
        }
        ActiveDialog::WebUiOverlay => {
            let rect = centered_rect(area, 64, 9);
            frame.render_widget(Clear, rect);
            let block = Block::default()
                .title(" Web UI Status ")
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style());
            let inner = block.inner(rect);
            frame.render_widget(block, rect);
            let lines = vec![
                Line::from(format!(
                    "Enabled: {}  Bind: http://{}",
                    state.config.webui.enabled, state.config.webui.bind
                )),
                Line::from(format!(
                    "TLS self-signed: {}",
                    state.config.webui.self_signed
                )),
                Line::from(Span::styled(
                    "Full HTTP/WebSocket remote Web UI launches in M3.",
                    state.theme.muted_style(),
                )),
                Line::from(""),
                Line::from(Span::styled(
                    "Press Esc or Enter to close",
                    state.theme.muted_style(),
                )),
            ];
            frame.render_widget(Paragraph::new(lines), inner);
        }
    }
}

fn yes_no_span<'a>(active: bool, text: &'a str, state: &TuiState) -> Span<'a> {
    if active {
        Span::styled(format!("[{text}]"), state.theme.highlight_style())
    } else {
        Span::styled(format!(" {text} "), state.theme.text_style())
    }
}
