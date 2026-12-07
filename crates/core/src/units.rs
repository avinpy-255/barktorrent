//! Parsing and formatting helpers for byte sizes, transfer rates, and durations.

use crate::CoreError;

/// Display unit system for byte sizes and rates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnitSystem {
    /// IEC binary units (`KiB`, `MiB`, `GiB`, base 1024).
    #[default]
    Binary,
    /// SI decimal units (`KB`, `MB`, `GB`, base 1000).
    Decimal,
}

/// Parses a human-readable transfer rate into bytes per second (`None` = unlimited).
///
/// Accepts `"unlimited"`, `"0"`, bare numbers, and numbers with IEC/SI-style suffixes
/// (`500K`, `2.5M`, `1G`, `500 KB/s`, `2 MiB/s`, case-insensitive).
///
/// # Errors
///
/// Returns [`CoreError::InvalidInput`] if the rate string cannot be parsed or overflows.
pub fn parse_rate(raw: &str) -> Result<Option<u64>, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput("rate cannot be empty".to_owned()));
    }
    if trimmed.eq_ignore_ascii_case("unlimited") {
        return Ok(None);
    }

    let cleaned = trimmed.replace(' ', "");
    let split_idx = cleaned
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(cleaned.len());

    let (num_part, unit_part) = cleaned.split_at(split_idx);
    if num_part.is_empty() || num_part.starts_with('.') || num_part.ends_with('.') {
        return Err(CoreError::InvalidInput(format!(
            "invalid rate \"{raw}\": expected a number like 500K, 2.5M, or unlimited"
        )));
    }

    let value: f64 = num_part.parse().map_err(|_| {
        CoreError::InvalidInput(format!(
            "invalid numeric rate \"{raw}\": expected e.g. 500K or 2.5M"
        ))
    })?;
    if !value.is_finite() || value < 0.0 {
        return Err(CoreError::InvalidInput(format!(
            "rate \"{raw}\" must be a non-negative finite number"
        )));
    }

    let unit_lower = unit_part.to_ascii_lowercase();
    let unit_no_rate = unit_lower.strip_suffix("/s").unwrap_or(&unit_lower);
    let multiplier: f64 = match unit_no_rate {
        "" | "b" => 1.0,
        "k" | "kb" | "kib" => 1024.0,
        "m" | "mb" | "mib" => 1024.0 * 1024.0,
        "g" | "gb" | "gib" => 1024.0 * 1024.0 * 1024.0,
        _ => {
            return Err(CoreError::InvalidInput(format!(
                "unknown rate unit in \"{raw}\": expected K, M, G, KB/s, MiB/s, or unlimited"
            )));
        }
    };

    let scaled = (value * multiplier).round();
    if !scaled.is_finite() || scaled > u64::MAX as f64 {
        return Err(CoreError::InvalidInput(format!(
            "rate \"{raw}\" exceeds maximum supported value"
        )));
    }

    let bytes = scaled as u64;
    if bytes == 0 {
        Ok(None)
    } else {
        Ok(Some(bytes))
    }
}

/// Parses a human-readable duration string (such as `"0"`, `"30s"`, `"15m"`, `"48h"`, `"7d"`).
///
/// Bare numbers are interpreted as seconds. Returns `0` for `"0"`.
///
/// # Errors
///
/// Returns [`CoreError::InvalidInput`] if the duration format is invalid.
pub fn parse_duration_secs(raw: &str) -> Result<u64, CoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidInput(
            "duration cannot be empty".to_owned(),
        ));
    }
    if trimmed == "0" {
        return Ok(0);
    }

    let split_idx = trimmed
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(trimmed.len());
    let (num_part, unit_part) = trimmed.split_at(split_idx);
    if num_part.is_empty() {
        return Err(CoreError::InvalidInput(format!(
            "invalid duration \"{raw}\": expected e.g. 30s, 15m, 48h, or 7d"
        )));
    }
    let val: u64 = num_part
        .parse()
        .map_err(|_| CoreError::InvalidInput(format!("invalid duration \"{raw}\"")))?;
    let mult: u64 = match unit_part.trim().to_ascii_lowercase().as_str() {
        "" | "s" | "sec" | "secs" => 1,
        "m" | "min" | "mins" => 60,
        "h" | "hr" | "hrs" => 3600,
        "d" | "day" | "days" => 86_400,
        _ => {
            return Err(CoreError::InvalidInput(format!(
                "unknown duration unit in \"{raw}\": expected s, m, h, or d"
            )));
        }
    };
    val.checked_mul(mult)
        .ok_or_else(|| CoreError::InvalidInput(format!("duration \"{raw}\" overflows")))
}

/// Formats a byte count using the configured [`UnitSystem`].
#[must_use]
pub fn format_bytes(bytes: u64, units: UnitSystem) -> String {
    let (base, suffixes): (f64, [&str; 5]) = match units {
        UnitSystem::Binary => (1024.0, ["B", "KiB", "MiB", "GiB", "TiB"]),
        UnitSystem::Decimal => (1000.0, ["B", "KB", "MB", "GB", "TB"]),
    };

    if bytes < base as u64 {
        return format!("{bytes} B");
    }

    let mut value = bytes as f64;
    let mut idx = 0;
    while value >= base && idx < suffixes.len() - 1 {
        value /= base;
        idx += 1;
    }

    if value >= 100.0 {
        format!("{value:.0} {}", suffixes[idx])
    } else {
        format!("{value:.1} {}", suffixes[idx])
    }
}

/// Formats a byte-per-second rate using the configured [`UnitSystem`].
#[must_use]
pub fn format_rate(bps: u64, units: UnitSystem) -> String {
    format!("{}/s", format_bytes(bps, units))
}

/// Formats an optional rate limit (`None` renders as `"unlimited"`).
#[must_use]
pub fn format_rate_limit(bps: Option<u64>, units: UnitSystem) -> String {
    match bps {
        None | Some(0) => "unlimited".to_owned(),
        Some(v) => format_rate(v, units),
    }
}

/// Formats an ETA in seconds into a compact human string (e.g. `2m 15s`, `1h 4m`).
#[must_use]
pub fn format_eta(secs: Option<u64>) -> String {
    let Some(s) = secs else {
        return "∞".to_owned();
    };
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        let m = s / 60;
        let rem = s % 60;
        if rem == 0 {
            format!("{m}m")
        } else {
            format!("{m}m {rem}s")
        }
    } else if s < 86_400 {
        let h = s / 3600;
        let m = (s % 3600) / 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    } else {
        let d = s / 86_400;
        let h = (s % 86_400) / 3600;
        format!("{d}d {h}h")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rate_table() {
        assert_eq!(parse_rate("unlimited").unwrap(), None);
        assert_eq!(parse_rate("UNLIMITED").unwrap(), None);
        assert_eq!(parse_rate("0").unwrap(), None);
        assert_eq!(parse_rate("500K").unwrap(), Some(500 * 1024));
        assert_eq!(parse_rate("500 KB/s").unwrap(), Some(500 * 1024));
        assert_eq!(
            parse_rate("2.5M").unwrap(),
            Some((2.5 * 1024.0 * 1024.0) as u64)
        );
        assert_eq!(parse_rate("1G").unwrap(), Some(1024 * 1024 * 1024));
        assert_eq!(parse_rate("2 MiB/s").unwrap(), Some(2 * 1024 * 1024));
        assert!(parse_rate("").is_err());
        assert!(parse_rate("abc").is_err());
        assert!(parse_rate("10T").is_err());
    }

    #[test]
    fn parse_duration_table() {
        assert_eq!(parse_duration_secs("0").unwrap(), 0);
        assert_eq!(parse_duration_secs("30s").unwrap(), 30);
        assert_eq!(parse_duration_secs("15m").unwrap(), 900);
        assert_eq!(parse_duration_secs("48h").unwrap(), 48 * 3600);
        assert_eq!(parse_duration_secs("7d").unwrap(), 7 * 86_400);
        assert!(parse_duration_secs("abc").is_err());
    }

    #[test]
    fn format_bytes_binary_and_decimal() {
        assert_eq!(format_bytes(512, UnitSystem::Binary), "512 B");
        assert_eq!(format_bytes(1024, UnitSystem::Binary), "1.0 KiB");
        assert_eq!(format_bytes(1000, UnitSystem::Decimal), "1.0 KB");
        assert_eq!(
            format_rate(12 * 1024 * 1024, UnitSystem::Binary),
            "12.0 MiB/s"
        );
    }
}
