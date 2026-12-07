//! TUI colour depth detection, Appendix A palette tokens, and progress/status glyphs.

use std::path::Path;

use bark_proto::TorrentState;
use ratatui::style::{Color, Modifier, Style};

/// Detected or configured terminal colour capability (`§13.8`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDepth {
    Truecolor,
    Color256,
    Color16,
    Mono,
}

/// Theme semantic tokens defined in Appendix A.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub name: String,
    pub depth: ColorDepth,
    pub accent: Color,
    pub accent_dim: Color,
    pub highlight_bg: Color,
    pub highlight_fg: Color,
    pub soft: Color,
    pub text: Color,
    pub muted: Color,
    pub success: Color,
    pub warning: Color,
    pub error: Color,
    pub border: Color,
    pub unicode: bool,
}

impl Theme {
    /// Resolves colour depth from `tui.color`, theme name, and environment variables (`§13.8`).
    #[must_use]
    pub fn detect_depth(
        config_color: &str,
        theme_name: &str,
        no_color: bool,
        colorterm: Option<&str>,
        term: Option<&str>,
        windows_wt: bool,
    ) -> ColorDepth {
        if no_color
            || config_color.eq_ignore_ascii_case("never")
            || theme_name.eq_ignore_ascii_case("mono")
        {
            return ColorDepth::Mono;
        }
        match config_color.to_ascii_lowercase().as_str() {
            "truecolor" | "24bit" => return ColorDepth::Truecolor,
            "256" => return ColorDepth::Color256,
            "16" => return ColorDepth::Color16,
            _ => {}
        }

        if let Some(ct) = colorterm {
            let lower = ct.to_ascii_lowercase();
            if lower.contains("truecolor") || lower.contains("24bit") {
                return ColorDepth::Truecolor;
            }
        }
        if let Some(t) = term {
            if t.to_ascii_lowercase().contains("256color") {
                return ColorDepth::Color256;
            }
        }
        if cfg!(windows) && !windows_wt && term.is_none() {
            return ColorDepth::Color16;
        }
        ColorDepth::Color16
    }

    /// Detects environment colour depth and builds a theme from `theme_name` (built-in or TOML path).
    #[must_use]
    pub fn from_config(theme_name: &str, config_color: &str) -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let colorterm = std::env::var("COLORTERM").ok();
        let term = std::env::var("TERM").ok();
        let windows_wt = std::env::var_os("WT_SESSION").is_some()
            || std::env::var_os("TERM_PROGRAM").is_some()
            || std::env::var_os("ConEmuPID").is_some();

        let depth = Self::detect_depth(
            config_color,
            theme_name,
            no_color,
            colorterm.as_deref(),
            term.as_deref(),
            windows_wt,
        );
        let unicode = detect_unicode_support(term.as_deref(), windows_wt, depth);
        Self::resolve(theme_name, depth, unicode)
    }

    /// Builds a theme for an explicit depth and Unicode capability (also used by snapshot tests).
    #[must_use]
    pub fn resolve(theme_name: &str, depth: ColorDepth, unicode: bool) -> Self {
        let trimmed = theme_name.trim();
        if trimmed.eq_ignore_ascii_case("mono") || depth == ColorDepth::Mono {
            return Self::mono(unicode);
        }
        if trimmed.eq_ignore_ascii_case("bark-light") {
            return Self::bark_light(depth, unicode);
        }
        if trimmed.eq_ignore_ascii_case("bark") || trimmed.is_empty() {
            return Self::bark(depth, unicode);
        }

        // Custom TOML theme path (`assets/themes/<name>.toml` or explicit path).
        let candidate = Path::new(trimmed);
        if candidate.exists() {
            if let Ok(custom) = Self::load_toml(candidate, depth, unicode) {
                return custom;
            }
        }
        Self::bark(depth, unicode)
    }

    /// Built-in dark `bark` theme (`Appendix A`).
    #[must_use]
    pub fn bark(depth: ColorDepth, unicode: bool) -> Self {
        match depth {
            ColorDepth::Truecolor => Self {
                name: "bark".to_owned(),
                depth,
                accent: Color::Rgb(0xEE, 0x8A, 0x2B),
                accent_dim: Color::Rgb(0xC4, 0x60, 0x1A),
                highlight_bg: Color::Rgb(0xEE, 0x8A, 0x2B),
                highlight_fg: Color::Rgb(0x14, 0x20, 0x3A),
                soft: Color::Rgb(0xFF, 0xE0, 0xB8),
                text: Color::Reset,
                muted: Color::Rgb(0x8A, 0x93, 0xA6),
                success: Color::Rgb(0x6C, 0xC2, 0x4A),
                warning: Color::Rgb(0xF2, 0xC1, 0x4E),
                error: Color::Rgb(0xFE, 0x3C, 0x00),
                border: Color::Rgb(0x3A, 0x4A, 0x6B),
                unicode,
            },
            ColorDepth::Color256 => Self {
                name: "bark".to_owned(),
                depth,
                accent: Color::Indexed(208),
                accent_dim: Color::Indexed(166),
                highlight_bg: Color::Indexed(208),
                highlight_fg: Color::Indexed(17),
                soft: Color::Indexed(223),
                text: Color::Reset,
                muted: Color::Indexed(245),
                success: Color::Indexed(113),
                warning: Color::Indexed(221),
                error: Color::Indexed(202),
                border: Color::Indexed(60),
                unicode,
            },
            ColorDepth::Color16 => Self {
                name: "bark".to_owned(),
                depth,
                accent: Color::LightYellow,
                accent_dim: Color::Yellow,
                highlight_bg: Color::Yellow,
                highlight_fg: Color::Black,
                soft: Color::White,
                text: Color::Reset,
                muted: Color::DarkGray,
                success: Color::Green,
                warning: Color::Yellow,
                error: Color::Red,
                border: Color::Blue,
                unicode,
            },
            ColorDepth::Mono => Self::mono(unicode),
        }
    }

    /// Built-in light-terminal `bark-light` theme (`Appendix A`).
    #[must_use]
    pub fn bark_light(depth: ColorDepth, unicode: bool) -> Self {
        match depth {
            ColorDepth::Truecolor => Self {
                name: "bark-light".to_owned(),
                depth,
                accent: Color::Rgb(0xC4, 0x60, 0x1A),
                accent_dim: Color::Rgb(0xEE, 0x8A, 0x2B),
                highlight_bg: Color::Rgb(0xC4, 0x60, 0x1A),
                highlight_fg: Color::Rgb(0xFF, 0xE0, 0xB8),
                soft: Color::Rgb(0x14, 0x20, 0x3A),
                text: Color::Reset,
                muted: Color::Rgb(0x5E, 0x67, 0x7A),
                success: Color::Rgb(0x2E, 0x7D, 0x32),
                warning: Color::Rgb(0xB2, 0x6A, 0x00),
                error: Color::Rgb(0xC6, 0x28, 0x28),
                border: Color::Rgb(0x3A, 0x4A, 0x6B),
                unicode,
            },
            ColorDepth::Color256 => Self {
                name: "bark-light".to_owned(),
                depth,
                accent: Color::Indexed(166),
                accent_dim: Color::Indexed(208),
                highlight_bg: Color::Indexed(166),
                highlight_fg: Color::Indexed(231),
                soft: Color::Indexed(17),
                text: Color::Reset,
                muted: Color::Indexed(242),
                success: Color::Indexed(28),
                warning: Color::Indexed(136),
                error: Color::Indexed(160),
                border: Color::Indexed(60),
                unicode,
            },
            ColorDepth::Color16 => Self {
                name: "bark-light".to_owned(),
                depth,
                accent: Color::Yellow,
                accent_dim: Color::LightYellow,
                highlight_bg: Color::Yellow,
                highlight_fg: Color::Black,
                soft: Color::Black,
                text: Color::Reset,
                muted: Color::DarkGray,
                success: Color::Green,
                warning: Color::Yellow,
                error: Color::Red,
                border: Color::Blue,
                unicode,
            },
            ColorDepth::Mono => Self::mono(unicode),
        }
    }

    /// Built-in monochrome theme (`NO_COLOR` or `color = "never"`).
    #[must_use]
    pub fn mono(unicode: bool) -> Self {
        Self {
            name: "mono".to_owned(),
            depth: ColorDepth::Mono,
            accent: Color::Reset,
            accent_dim: Color::Reset,
            highlight_bg: Color::Reset,
            highlight_fg: Color::Reset,
            soft: Color::Reset,
            text: Color::Reset,
            muted: Color::Reset,
            success: Color::Reset,
            warning: Color::Reset,
            error: Color::Reset,
            border: Color::Reset,
            unicode,
        }
    }

    fn load_toml(path: &Path, depth: ColorDepth, unicode: bool) -> Result<Self, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        let val: toml::Value = toml::from_str(&raw).map_err(|e| e.to_string())?;
        let table = val
            .get("colors")
            .and_then(toml::Value::as_table)
            .or_else(|| val.as_table())
            .ok_or_else(|| "invalid theme TOML".to_owned())?;

        let mut base = Self::bark(depth, unicode);
        base.name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "custom".to_owned());
        if depth == ColorDepth::Truecolor {
            let map_hex = |k: &str, target: &mut Color| {
                if let Some(hex) = table.get(k).and_then(toml::Value::as_str) {
                    if let Some(c) = parse_hex_color(hex) {
                        *target = c;
                    }
                }
            };
            map_hex("accent", &mut base.accent);
            map_hex("accent_dim", &mut base.accent_dim);
            map_hex("highlight_bg", &mut base.highlight_bg);
            map_hex("highlight_fg", &mut base.highlight_fg);
            map_hex("soft", &mut base.soft);
            map_hex("muted", &mut base.muted);
            map_hex("success", &mut base.success);
            map_hex("warning", &mut base.warning);
            map_hex("error", &mut base.error);
            map_hex("border", &mut base.border);
        }
        Ok(base)
    }

    #[must_use]
    pub fn is_mono(&self) -> bool {
        self.depth == ColorDepth::Mono
    }

    #[must_use]
    pub fn accent_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
                .fg(self.accent)
                .add_modifier(Modifier::BOLD)
        }
    }

    #[must_use]
    pub fn accent_dim_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.accent_dim)
        }
    }

    #[must_use]
    pub fn highlight_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::default()
                .bg(self.highlight_bg)
                .fg(self.highlight_fg)
                .add_modifier(Modifier::BOLD)
        }
    }

    #[must_use]
    pub fn soft_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.soft)
        }
    }

    #[must_use]
    pub fn text_style(&self) -> Style {
        Style::default().fg(self.text)
    }

    #[must_use]
    pub fn muted_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::DIM)
        } else {
            Style::default().fg(self.muted)
        }
    }

    #[must_use]
    pub fn border_style(&self) -> Style {
        Style::default().fg(self.border)
    }

    #[must_use]
    pub fn success_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(self.success)
        }
    }

    #[must_use]
    pub fn warning_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default().fg(self.warning)
        }
    }

    #[must_use]
    pub fn error_style(&self) -> Style {
        if self.is_mono() {
            Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else {
            Style::default().fg(self.error).add_modifier(Modifier::BOLD)
        }
    }
}

fn detect_unicode_support(term: Option<&str>, windows_wt: bool, depth: ColorDepth) -> bool {
    if depth == ColorDepth::Mono {
        return false;
    }
    if term.is_some_and(|t| t.eq_ignore_ascii_case("linux") || t.eq_ignore_ascii_case("dumb")) {
        return false;
    }
    if cfg!(windows) && !windows_wt && term.is_none() {
        return false;
    }
    true
}

fn parse_hex_color(raw: &str) -> Option<Color> {
    let hex = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color::Rgb(r, g, b))
}

/// Renders a torrent progress bar (`§13.3`): 1/8-block Unicode glyphs in truecolor/256,
/// `[####----]` ASCII fallback in plain/mono/16-colour mode.
#[must_use]
pub fn render_progress_bar(progress: f32, width: usize, unicode: bool) -> String {
    if width == 0 {
        return String::new();
    }
    let p = progress.clamp(0.0, 1.0);
    if !unicode {
        if width < 3 {
            return "#".repeat(width);
        }
        let inner = width - 2;
        let filled = ((p * inner as f32).round() as usize).min(inner);
        let empty = inner - filled;
        return format!("[{}{}]", "#".repeat(filled), "-".repeat(empty));
    }

    const BLOCKS: [char; 8] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉'];
    let eighths_total = (p * (width * 8) as f32).round() as usize;
    let full = (eighths_total / 8).min(width);
    let rem = if full < width { eighths_total % 8 } else { 0 };

    let mut out = String::with_capacity(width * 3);
    for _ in 0..full {
        out.push('█');
    }
    if full < width {
        if rem > 0 {
            out.push(BLOCKS[rem]);
        } else {
            out.push('░');
        }
        for _ in (full + 1)..width {
            out.push('░');
        }
    }
    out
}

/// Braille spinner frames (`80 ms`, `§13.3`).
#[must_use]
pub fn braille_spinner(tick: usize, unicode: bool) -> &'static str {
    if !unicode {
        const ASCII: [&str; 4] = ["|", "/", "-", "\\"];
        return ASCII[tick % ASCII.len()];
    }
    const BRAILLE: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    BRAILLE[tick % BRAILLE.len()]
}

/// Accessible state badge `(symbol, label)` (`§13.3`).
#[must_use]
pub fn state_badge(
    state: TorrentState,
    unicode: bool,
    spinner_tick: usize,
) -> (&'static str, &'static str) {
    match state {
        TorrentState::FetchingMetadata => (
            if unicode {
                braille_spinner(spinner_tick, true)
            } else {
                "?"
            },
            "meta",
        ),
        TorrentState::Downloading => (if unicode { "↓" } else { "v" }, "dl"),
        TorrentState::Seeding => (if unicode { "↑" } else { "^" }, "seed"),
        TorrentState::Paused => (if unicode { "‖" } else { "||" }, "paused"),
        TorrentState::Queued => (if unicode { "…" } else { "..." }, "queued"),
        TorrentState::Checking => (
            if unicode {
                braille_spinner(spinner_tick, true)
            } else {
                "*"
            },
            "check",
        ),
        TorrentState::Moving => (
            if unicode {
                braille_spinner(spinner_tick, true)
            } else {
                ">"
            },
            "move",
        ),
        TorrentState::Error => (if unicode { "✖" } else { "x" }, "error"),
        TorrentState::Completed => (if unicode { "✔" } else { "ok" }, "done"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_color_depths() {
        assert_eq!(
            Theme::detect_depth("auto", "bark", true, Some("truecolor"), None, true),
            ColorDepth::Mono
        );
        assert_eq!(
            Theme::detect_depth("never", "bark", false, Some("truecolor"), None, true),
            ColorDepth::Mono
        );
        assert_eq!(
            Theme::detect_depth("auto", "mono", false, Some("truecolor"), None, true),
            ColorDepth::Mono
        );
        assert_eq!(
            Theme::detect_depth("auto", "bark", false, Some("truecolor"), None, true),
            ColorDepth::Truecolor
        );
        assert_eq!(
            Theme::detect_depth("auto", "bark", false, None, Some("xterm-256color"), true),
            ColorDepth::Color256
        );
        assert_eq!(
            Theme::detect_depth("auto", "bark", false, None, Some("xterm"), true),
            ColorDepth::Color16
        );
    }

    #[test]
    fn renders_unicode_and_ascii_progress_bars() {
        assert_eq!(render_progress_bar(0.5, 10, false), "[####----]");
        assert_eq!(render_progress_bar(1.0, 6, false), "[####]");
        let uni = render_progress_bar(0.5, 8, true);
        assert_eq!(uni.chars().count(), 8);
        assert!(uni.starts_with("████"));
    }
}
