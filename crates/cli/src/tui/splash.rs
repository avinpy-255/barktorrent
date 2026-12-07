//! Collapsible 5-row header banner and full-screen ASCII dog splash (`Appendix B`).

use std::path::Path;
use std::time::{Duration, Instant};

use bark_core::shorten_home;
use crossterm::event::{self, Event, KeyEventKind};
use ratatui::backend::Backend;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::{Frame, Terminal};

use crate::tui::theme::Theme;

/// Full 47×88 ASCII dog embedded from `assets/branding/bark_torrent_dog_ascii.txt`.
pub const SPLASH_DOG_ASCII: &str =
    include_str!("../../../../assets/branding/bark_torrent_dog_ascii.txt");

/// Standard 5-row banner mascot (`Appendix B`).
pub const BANNER_DOG_LINES: [&str; 5] = [
    r"  / \__         ",
    r" (    @\___     ",
    r" /         O    ",
    r"/   (_____/     ",
    r"/_____/   U     ",
];

/// Renders the 5-row collapsible banner (`Appendix B`).
pub fn render_banner(frame: &mut Frame<'_>, area: Rect, theme: &Theme, download_dir: &Path) {
    if area.height < 5 || area.width < 20 {
        return;
    }
    let version = env!("CARGO_PKG_VERSION");
    let dl_display = shorten_home(download_dir);

    let lines = vec![
        Line::from(vec![Span::styled(
            BANNER_DOG_LINES[0],
            theme.accent_dim_style(),
        )]),
        Line::from(vec![
            Span::styled(BANNER_DOG_LINES[1], theme.accent_dim_style()),
            Span::styled(
                format!("Bark Torrent v{version}"),
                theme.accent_style().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(BANNER_DOG_LINES[2], theme.accent_dim_style()),
            Span::styled("open-source torrent client", theme.soft_style()),
        ]),
        Line::from(vec![
            Span::styled(BANNER_DOG_LINES[3], theme.accent_dim_style()),
            Span::styled(dl_display, theme.soft_style()),
        ]),
        Line::from(vec![Span::styled(
            BANNER_DOG_LINES[4],
            theme.accent_dim_style(),
        )]),
    ];

    frame.render_widget(Paragraph::new(lines), area);
}

/// Renders the splash screen into any `ratatui` frame (`Appendix B`).
/// Falls back to the centred 5-row banner if the terminal is smaller than `90x50`.
pub fn render_splash_frame(frame: &mut Frame<'_>, theme: &Theme, download_dir: &Path) {
    let area = frame.area();
    if area.width < 90 || area.height < 50 {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Fill(1),
                Constraint::Length(5),
                Constraint::Fill(1),
            ])
            .split(area);
        let h_chunks = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Fill(1),
                Constraint::Length(area.width.min(60)),
                Constraint::Fill(1),
            ])
            .split(chunks[1]);
        render_banner(frame, h_chunks[1], theme, download_dir);
        return;
    }

    let dog_lines: Vec<&str> = SPLASH_DOG_ASCII.lines().collect();
    let total_h = (dog_lines.len() as u16).saturating_add(3);
    let top_pad = area.height.saturating_sub(total_h) / 2;

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(top_pad),
            Constraint::Length(dog_lines.len() as u16),
            Constraint::Length(3),
            Constraint::Min(0),
        ])
        .split(area);

    let dog_text: Vec<Line<'_>> = dog_lines
        .into_iter()
        .map(|l| Line::from(Span::styled(l, theme.accent_dim_style())))
        .collect();
    frame.render_widget(
        Paragraph::new(dog_text).alignment(Alignment::Center),
        chunks[1],
    );

    let version = env!("CARGO_PKG_VERSION");
    let caption = vec![
        Line::from(""),
        Line::from(Span::styled(
            format!("Bark Torrent v{version}"),
            theme.accent_style().add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            "open-source torrent client  —  press any key",
            theme.soft_style(),
        )),
    ];
    frame.render_widget(
        Paragraph::new(caption).alignment(Alignment::Center),
        chunks[2],
    );
}

/// Shows the splash for up to 1.5s or until any key/click is pressed (`Appendix B`).
pub fn show_splash<B: Backend>(
    terminal: &mut Terminal<B>,
    theme: &Theme,
    download_dir: &Path,
) -> std::io::Result<()> {
    let deadline = Instant::now() + Duration::from_millis(1500);
    loop {
        terminal.draw(|f| render_splash_frame(f, theme, download_dir))?;
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let wait = (deadline - now).min(Duration::from_millis(50));
        if event::poll(wait)? {
            match event::read()? {
                Event::Key(k) if k.kind == KeyEventKind::Press => break,
                Event::Mouse(_) => break,
                Event::Resize(_, _) => continue,
                _ => {}
            }
        }
    }
    Ok(())
}
