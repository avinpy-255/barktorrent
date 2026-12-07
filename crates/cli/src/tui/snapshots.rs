//! `ratatui::backend::TestBackend` + `insta` snapshot and `NFR-07` performance tests (`§13`, `§21.1`).

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Instant;

use bark_core::config::Config;
use bark_proto::{
    FileEntry, FilePriority, NoticeLevel, PeerInfo, SessionSnapshot, SessionStats, TorrentDetails,
    TorrentState, TorrentSummary, TrackerInfo,
};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use tui_textarea::TextArea;

use crate::tui::splash::render_splash_frame;
use crate::tui::state::{ActiveDialog, DetailsTab, Focus, PromptHistory, TuiState};
use crate::tui::theme::{ColorDepth, Theme};
use crate::tui::ui::render;

fn sample_torrents() -> Vec<TorrentSummary> {
    vec![
        TorrentSummary {
            id: 1,
            info_hash: "11".repeat(20),
            name: "Ubuntu-24.04.1-desktop-amd64.iso".to_owned(),
            state: TorrentState::Downloading,
            progress: 0.64,
            size: 5_400_000_000,
            downloaded: 3_456_000_000,
            uploaded: 512_000_000,
            down_rate: 12_400_000,
            up_rate: 850_000,
            eta: Some(156),
            ratio: 0.15,
            peers: 28,
            seeds: 14,
            labels: vec!["linux".to_owned()],
            category: None,
            queue_pos: 1,
            added_at: "2026-12-01T10:00:00Z".to_owned(),
            completed_at: None,
            error: None,
        },
        TorrentSummary {
            id: 2,
            info_hash: "22".repeat(20),
            name: "Big.Buck.Bunny.2160p.mkv".to_owned(),
            state: TorrentState::Seeding,
            progress: 1.0,
            size: 1_200_000_000,
            downloaded: 1_200_000_000,
            uploaded: 2_040_000_000,
            down_rate: 0,
            up_rate: 1_900_000,
            eta: None,
            ratio: 1.70,
            peers: 9,
            seeds: 3,
            labels: vec!["media".to_owned()],
            category: None,
            queue_pos: 2,
            added_at: "2026-12-02T10:00:00Z".to_owned(),
            completed_at: Some("2026-12-02T11:00:00Z".to_owned()),
            error: None,
        },
        TorrentSummary {
            id: 3,
            info_hash: "33".repeat(20),
            name: "debian-12.7.0-netinst.iso".to_owned(),
            state: TorrentState::Paused,
            progress: 0.25,
            size: 680_000_000,
            downloaded: 170_000_000,
            uploaded: 0,
            down_rate: 0,
            up_rate: 0,
            eta: None,
            ratio: 0.0,
            peers: 0,
            seeds: 0,
            labels: Vec::new(),
            category: None,
            queue_pos: 3,
            added_at: "2026-12-03T10:00:00Z".to_owned(),
            completed_at: None,
            error: None,
        },
    ]
}

fn sample_state(depth: ColorDepth, unicode: bool) -> TuiState {
    let mut cfg = Config::default();
    cfg.general.download_dir = "/tmp/downloads".to_owned();
    let theme = Theme::bark(depth, unicode);
    let mut state = TuiState::new(cfg, theme, PromptHistory::in_memory(20));
    state.apply_snapshot(SessionSnapshot {
        seq: 1,
        torrents: sample_torrents(),
        stats: SessionStats {
            down_rate: 12_400_000,
            up_rate: 2_750_000,
            active: 2,
            downloading: 1,
            seeding: 1,
            paused: 1,
            queued: 0,
            peers: 37,
            dht_nodes: 240,
            free_disk: 50_000_000_000,
            alt_speed: false,
            schedule_mode: "manual".to_owned(),
            uptime: 120,
        },
        config_version: 1,
    });
    state
}

fn render_to_string(state: &mut TuiState, width: u16, height: u16, prompt: &str) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap();
    let mut ta = TextArea::default();
    if !prompt.is_empty() {
        ta.insert_str(prompt);
    }
    terminal
        .draw(|f| {
            let _ = render(f, state, &ta);
        })
        .unwrap();
    buffer_to_string(terminal.backend().buffer())
}

fn buffer_to_string(buf: &ratatui::buffer::Buffer) -> String {
    let area = buf.area;
    let mut out = String::new();
    for y in 0..area.height {
        let mut line = String::new();
        for x in 0..area.width {
            line.push_str(buf[(x, y)].symbol());
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

#[test]
fn snapshot_compact_48x12_mono() {
    let mut state = sample_state(ColorDepth::Mono, false);
    let rendered = render_to_string(&mut state, 48, 12, "");
    insta::assert_snapshot!(rendered);
}

#[test]
fn snapshot_narrow_60x15_16color() {
    let mut state = sample_state(ColorDepth::Color16, false);
    let rendered = render_to_string(&mut state, 60, 15, "");
    insta::assert_snapshot!(rendered);
}

#[test]
fn snapshot_standard_80x24_truecolor() {
    let mut state = sample_state(ColorDepth::Truecolor, true);
    state.set_notice(
        NoticeLevel::Success,
        "Added \"debian-12.7.0-netinst.iso\" (id 3)",
    );
    let rendered = render_to_string(&mut state, 80, 24, "");
    insta::assert_snapshot!(rendered);
}

#[test]
fn snapshot_wide_120x40_with_banner() {
    let mut state = sample_state(ColorDepth::Truecolor, true);
    state.banner_collapsed = false;
    state.focus = Focus::Prompt;
    let rendered = render_to_string(&mut state, 120, 40, "/limit ");
    insta::assert_snapshot!(rendered);
}

#[test]
fn snapshot_ultrawide_200x60_details_right_mono() {
    let mut state = sample_state(ColorDepth::Mono, false);
    state.banner_collapsed = false;
    state.details_open = true;
    state.details_tab = DetailsTab::Files;
    state.details = Some(TorrentDetails {
        id: 1,
        info_hash: "11".repeat(20),
        name: "Ubuntu-24.04.1-desktop-amd64.iso".to_owned(),
        state: TorrentState::Downloading,
        progress: 0.64,
        size: 5_400_000_000,
        downloaded: 3_456_000_000,
        uploaded: 512_000_000,
        down_rate: 12_400_000,
        up_rate: 850_000,
        eta: Some(156),
        ratio: 0.15,
        peer_count: 28,
        seeds: 14,
        labels: vec!["linux".to_owned()],
        category: None,
        queue_pos: 1,
        added_at: "2026-12-01T10:00:00Z".to_owned(),
        completed_at: None,
        error: None,
        save_path: PathBuf::from("/tmp/downloads"),
        piece_size: 4_194_304,
        pieces: 1288,
        private: false,
        magnet: format!("magnet:?xt=urn:btih:{}", "11".repeat(20)),
        comment: Some("Ubuntu Official".to_owned()),
        created_by: Some("mktorrent".to_owned()),
        files: vec![FileEntry {
            index: 0,
            path: "ubuntu-24.04.1-desktop-amd64.iso".to_owned(),
            size: 5_400_000_000,
            progress: 0.64,
            priority: FilePriority::Normal,
        }],
        peers: vec![PeerInfo {
            addr: "198.51.100.1:51413".to_owned(),
            client: Some("Bark/0.1".to_owned()),
            flags: vec!["live".to_owned()],
            progress: 1.0,
            down_rate: 1_500_000,
            up_rate: 0,
            source: "dht".to_owned(),
        }],
        trackers: vec![TrackerInfo {
            url: "udp://tracker.example.org:6969/announce".to_owned(),
            tier: 0,
            status: "working".to_owned(),
            seeders: Some(14),
            leechers: Some(28),
            last_announce: None,
            next_announce: None,
            message: None,
        }],
    });
    let rendered = render_to_string(&mut state, 200, 60, "");
    insta::assert_snapshot!(rendered);
}

#[test]
fn snapshot_empty_and_disconnected_states() {
    let mut cfg = Config::default();
    cfg.general.download_dir = "/tmp/downloads".to_owned();
    let mut empty = TuiState::new(
        cfg,
        Theme::bark(ColorDepth::Truecolor, true),
        PromptHistory::in_memory(10),
    );
    let empty_str = render_to_string(&mut empty, 80, 24, "");
    insta::assert_snapshot!("empty_80x24", empty_str);

    let mut disconnected = sample_state(ColorDepth::Truecolor, true);
    disconnected.connected = false;
    disconnected.reconnecting = true;
    disconnected.set_notice(NoticeLevel::Error, "Daemon unreachable");
    let disc_str = render_to_string(&mut disconnected, 80, 24, "");
    insta::assert_snapshot!("disconnected_error_80x24", disc_str);
}

#[test]
fn snapshot_dialogs_remove_and_help() {
    let mut state = sample_state(ColorDepth::Truecolor, true);
    state.dialog = Some(ActiveDialog::ConfirmRemove {
        ids: vec![1],
        names: vec!["Ubuntu-24.04.1-desktop-amd64.iso".to_owned()],
        selected_btn: 2,
    });
    let rm_str = render_to_string(&mut state, 80, 24, "");
    insta::assert_snapshot!("confirm_remove_80x24", rm_str);

    state.dialog = Some(ActiveDialog::HelpOverlay {
        scroll: 0,
        filter: None,
    });
    let help_str = render_to_string(&mut state, 80, 24, "");
    insta::assert_snapshot!("help_overlay_80x24", help_str);

    state.dialog = Some(ActiveDialog::AddFileSelect {
        id: 1,
        name: "Ubuntu".to_owned(),
        files: vec![FileEntry {
            index: 0,
            path: "ubuntu.iso".to_owned(),
            size: 1_000_000,
            progress: 0.0,
            priority: FilePriority::Normal,
        }],
        selected: HashSet::from([0]),
        cursor: 0,
    });
    let add_str = render_to_string(&mut state, 80, 24, "");
    insta::assert_snapshot!("add_file_select_80x24", add_str);
}

#[test]
fn snapshot_splash_large_and_small_fallback() {
    let dl = PathBuf::from("/tmp/downloads");
    let theme = Theme::bark(ColorDepth::Truecolor, true);

    let mut term_large = Terminal::new(TestBackend::new(100, 55)).unwrap();
    term_large
        .draw(|f| render_splash_frame(f, &theme, &dl))
        .unwrap();
    insta::assert_snapshot!(
        "splash_100x55",
        buffer_to_string(term_large.backend().buffer())
    );

    let mut term_small = Terminal::new(TestBackend::new(70, 25)).unwrap();
    term_small
        .draw(|f| render_splash_frame(f, &theme, &dl))
        .unwrap();
    insta::assert_snapshot!(
        "splash_small_fallback_70x25",
        buffer_to_string(term_small.backend().buffer())
    );
}

#[test]
fn nfr_07_5000_torrents_renders_fast() {
    let mut cfg = Config::default();
    cfg.general.download_dir = "/tmp/downloads".to_owned();
    let mut state = TuiState::new(
        cfg,
        Theme::bark(ColorDepth::Truecolor, true),
        PromptHistory::in_memory(10),
    );
    let torrents: Vec<TorrentSummary> = (1..=5000)
        .map(|i| TorrentSummary {
            id: i,
            info_hash: format!("{i:040x}"),
            name: format!("linux-distro-image-{i:04}.iso"),
            state: if i % 2 == 0 {
                TorrentState::Downloading
            } else {
                TorrentState::Seeding
            },
            progress: ((i % 100) as f32) / 100.0,
            size: 2_000_000_000,
            downloaded: 1_000_000_000,
            uploaded: 500_000_000,
            down_rate: 1_024_000,
            up_rate: 256_000,
            eta: Some(120),
            ratio: 0.5,
            peers: 12,
            seeds: 4,
            labels: vec!["iso".to_owned()],
            category: None,
            queue_pos: i,
            added_at: "2026-12-01T00:00:00Z".to_owned(),
            completed_at: None,
            error: None,
        })
        .collect();
    state.apply_snapshot(SessionSnapshot {
        seq: 1,
        torrents,
        stats: SessionStats::default(),
        config_version: 1,
    });

    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let ta = TextArea::default();
    let started = Instant::now();
    terminal
        .draw(|f| {
            let _ = render(f, &mut state, &ta);
        })
        .unwrap();
    let elapsed = started.elapsed();
    // Virtualized rendering ensures 5,000 torrents render in well under 16ms in release
    // (debug test binary bound is generous for shared CI runners).
    assert!(
        elapsed.as_millis() < 250,
        "5,000-torrent frame took {}ms",
        elapsed.as_millis()
    );
}
