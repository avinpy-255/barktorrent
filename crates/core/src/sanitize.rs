//! Input size validation, torrent path sanitization, and write-root checks (`SEC-01`, `SEC-02`, `SEC-05`).

use std::path::{Component, Path, PathBuf};

use crate::CoreError;

/// Maximum `.torrent` file or peer metadata payload size in bytes (10 MiB, `SEC-02`).
pub const MAX_TORRENT_BYTES: usize = 10 * 1024 * 1024;

/// Maximum number of files permitted in a single torrent (`SEC-02`).
pub const MAX_TORRENT_FILES: usize = 100_000;

/// Maximum length in bytes for a single path component (`SEC-02`).
pub const MAX_PATH_COMPONENT_BYTES: usize = 255;

const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Validates that a `.torrent` payload does not exceed `MAX_TORRENT_BYTES` (`SEC-02`).
///
/// # Errors
///
/// Returns [`CoreError::InvalidTorrent`] if the payload is empty or exceeds 10 MiB.
pub fn validate_torrent_bytes_len(len: usize) -> Result<(), CoreError> {
    if len == 0 {
        return Err(CoreError::InvalidTorrent(
            "torrent data is empty".to_owned(),
        ));
    }
    if len > MAX_TORRENT_BYTES {
        return Err(CoreError::InvalidTorrent(format!(
            "torrent metadata ({len} bytes) exceeds maximum allowed size ({MAX_TORRENT_BYTES} bytes)"
        )));
    }
    Ok(())
}

/// Validates that a torrent does not declare more than `MAX_TORRENT_FILES` files (`SEC-02`).
///
/// # Errors
///
/// Returns [`CoreError::InvalidTorrent`] if `count` exceeds the limit.
pub fn validate_file_count(count: usize) -> Result<(), CoreError> {
    if count > MAX_TORRENT_FILES {
        return Err(CoreError::InvalidTorrent(format!(
            "torrent contains {count} files, exceeding limit of {MAX_TORRENT_FILES}"
        )));
    }
    Ok(())
}

/// Sanitizes a single relative path component from torrent metadata (`SEC-01`).
fn sanitize_component(raw: &str) -> Result<String, CoreError> {
    if raw.is_empty() || raw == "." || raw == ".." {
        return Err(CoreError::InvalidTorrent(format!(
            "unsafe path component \"{raw}\" in torrent metadata"
        )));
    }
    if raw.contains('\0') || raw.chars().any(char::is_control) {
        return Err(CoreError::InvalidTorrent(
            "control character in torrent file path".to_owned(),
        ));
    }
    // Reject Windows drive letter prefixes such as `C:` or `C:\...`.
    let bytes = raw.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(CoreError::InvalidTorrent(format!(
            "drive-letter prefix not allowed in torrent path \"{raw}\""
        )));
    }

    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => out.push('_'),
            _ => out.push(ch),
        }
    }

    // Trim trailing spaces/dots which Windows shells strip silently.
    while out.ends_with(' ') || out.ends_with('.') {
        out.pop();
    }
    if out.is_empty() {
        return Err(CoreError::InvalidTorrent(
            "empty path component after sanitization".to_owned(),
        ));
    }

    // Escape Windows reserved device names regardless of extension (e.g. `CON`, `NUL.txt`).
    let stem = out.split('.').next().unwrap_or(&out);
    if WINDOWS_RESERVED_NAMES
        .iter()
        .any(|reserved| stem.eq_ignore_ascii_case(reserved))
    {
        out.insert(0, '_');
    }

    if out.len() > MAX_PATH_COMPONENT_BYTES {
        return Err(CoreError::InvalidTorrent(format!(
            "path component exceeds {MAX_PATH_COMPONENT_BYTES} bytes"
        )));
    }

    Ok(out)
}

/// Sanitizes a relative file path from torrent metadata and ensures that joining it
/// to `save_root` stays strictly inside `save_root` (`SEC-01`).
///
/// # Errors
///
/// Returns [`CoreError::InvalidTorrent`] if the path is empty, absolute, attempts traversal,
/// or produces an invalid component.
pub fn sanitize_relative_path(save_root: &Path, raw_rel: &Path) -> Result<PathBuf, CoreError> {
    if raw_rel.is_absolute() {
        return Err(CoreError::InvalidTorrent(format!(
            "absolute path not allowed in torrent metadata: {}",
            raw_rel.display()
        )));
    }

    let raw_str = raw_rel.to_string_lossy();
    // Split on both `/` and `\` so Windows-style traversal inside Linux torrents is caught too.
    let mut sanitized = PathBuf::new();
    let mut component_count = 0usize;

    for part in raw_str.split(['/', '\\']) {
        if part.is_empty() {
            // Reject leading `/` or `\` (absolute/UNC paths).
            if component_count == 0 {
                return Err(CoreError::InvalidTorrent(format!(
                    "absolute or leading-separator path not allowed: {}",
                    raw_rel.display()
                )));
            }
            continue;
        }
        let clean = sanitize_component(part)?;
        sanitized.push(clean);
        component_count += 1;
    }

    if component_count == 0 {
        return Err(CoreError::InvalidTorrent(
            "empty relative path in torrent metadata".to_owned(),
        ));
    }

    // Verify all components are normal and final path starts with normalized save_root.
    if sanitized
        .components()
        .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(CoreError::InvalidTorrent(
            "non-normal path component after sanitization".to_owned(),
        ));
    }

    let joined = save_root.join(&sanitized);
    if !joined.starts_with(save_root) {
        return Err(CoreError::InvalidTorrent(
            "sanitized path escapes save root".to_owned(),
        ));
    }

    Ok(sanitized)
}

/// Checks whether `target` lies inside at least one of `allowed_roots` (`SEC-05`).
///
/// Existing paths are canonicalized; non-existent paths have their deepest existing
/// ancestor canonicalized and the remaining relative components appended.
///
/// # Errors
///
/// Returns [`CoreError::PermissionDenied`] if `target` is outside all allowed roots.
pub fn check_allowed_root(target: &Path, allowed_roots: &[PathBuf]) -> Result<PathBuf, CoreError> {
    if allowed_roots.is_empty() {
        return Err(CoreError::PermissionDenied(
            "no allowed_roots configured".to_owned(),
        ));
    }

    let norm_target = normalize_for_containment(target)?;
    for root in allowed_roots {
        let norm_root = normalize_for_containment(root)?;
        if norm_target.starts_with(&norm_root) {
            return Ok(norm_target);
        }
    }

    Err(CoreError::PermissionDenied(format!(
        "path \"{}\" is outside allowed_roots",
        target.display()
    )))
}

fn normalize_for_containment(path: &Path) -> Result<PathBuf, CoreError> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    // Walk backwards until an existing ancestor can be canonicalized.
    let mut existing = abs.clone();
    let mut tail = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        tail.push(name.to_os_string());
        if !existing.pop() {
            break;
        }
    }

    let mut base = if existing.exists() {
        std::fs::canonicalize(&existing)?
    } else {
        existing
    };

    for seg in tail.into_iter().rev() {
        let s = seg.to_string_lossy();
        if s == ".." {
            base.pop();
        } else if s != "." {
            base.push(seg);
        }
    }

    Ok(base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_traversal_and_absolute_paths() {
        let root = Path::new("/tmp/downloads");
        assert!(sanitize_relative_path(root, Path::new("../.bashrc")).is_err());
        assert!(sanitize_relative_path(root, Path::new("foo/../../bar")).is_err());
        assert!(sanitize_relative_path(root, Path::new("/etc/passwd")).is_err());
        assert!(sanitize_relative_path(root, Path::new("C:\\Windows\\system32")).is_err());
        assert!(sanitize_relative_path(root, Path::new("bad\0name")).is_err());
    }

    #[test]
    fn escapes_windows_reserved_and_special_chars() {
        let root = Path::new("/tmp/downloads");
        let p = sanitize_relative_path(root, Path::new("dir/CON.txt")).unwrap();
        assert_eq!(p, PathBuf::from("dir/_CON.txt"));

        let p2 = sanitize_relative_path(root, Path::new("a<b>c:d.iso")).unwrap();
        assert_eq!(p2, PathBuf::from("a_b_c_d.iso"));
    }

    #[test]
    fn check_allowed_root_enforces_containment() {
        let tmp = tempfile::tempdir().unwrap();
        let downloads = tmp.path().join("downloads");
        std::fs::create_dir_all(&downloads).unwrap();

        let ok_dest = downloads.join("ubuntu");
        assert!(check_allowed_root(&ok_dest, std::slice::from_ref(&downloads)).is_ok());

        let escape_dest = downloads.join("..").join("secret");
        assert!(check_allowed_root(&escape_dest, std::slice::from_ref(&downloads)).is_err());
    }
}
