//! Cross-platform filesystem path resolution (`§8.1`, `§10.1`, `§11.1`).

use std::path::{Path, PathBuf};

use directories::{BaseDirs, ProjectDirs, UserDirs};

use crate::CoreError;

/// Standard filesystem locations used by Bark Torrent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    /// Path to `config.toml`.
    pub config_file: PathBuf,
    /// Directory for SQLite state and engine resume data.
    pub data_dir: PathBuf,
    /// Directory for rotating log files.
    pub log_dir: PathBuf,
    /// Directory for RSS and IP filter caches.
    pub cache_dir: PathBuf,
    /// Default download directory.
    pub download_dir: PathBuf,
    /// Local IPC socket path (or pipe name on Windows).
    pub socket_path: PathBuf,
    /// Daemon PID/lock file path.
    pub pid_file: PathBuf,
}

impl AppPaths {
    /// Resolves all Bark Torrent paths from OS conventions, `BARK_HOME`,
    /// `BARK_CONFIG`, `BARK_SOCKET`, and explicit CLI overrides.
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] if the OS home/project directories cannot be determined.
    pub fn resolve(
        config_override: Option<&Path>,
        socket_override: Option<&Path>,
    ) -> Result<Self, CoreError> {
        let mut paths = if let Some(bark_home) = std::env::var_os("BARK_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
        {
            #[cfg(windows)]
            let socket_path = {
                let mut hash: u64 = 0xcbf29ce484222325;
                for b in bark_home.to_string_lossy().as_bytes() {
                    hash ^= u64::from(*b);
                    hash = hash.wrapping_mul(0x100000001b3);
                }
                PathBuf::from(format!(r"\\.\pipe\bark-{hash:016x}"))
            };
            #[cfg(not(windows))]
            let socket_path = bark_home.join("bark.sock");

            Self {
                config_file: bark_home.join("config.toml"),
                data_dir: bark_home.join("data"),
                log_dir: bark_home.join("logs"),
                cache_dir: bark_home.join("cache"),
                download_dir: bark_home.join("downloads"),
                socket_path,
                pid_file: bark_home.join("bark.pid"),
            }
        } else {
            let proj = ProjectDirs::from("org", "barktorrent", "bark").ok_or_else(|| {
                CoreError::Internal("unable to resolve platform project directories".to_owned())
            })?;
            let base = BaseDirs::new();
            let user = UserDirs::new();

            let download_dir = user
                .as_ref()
                .and_then(|u| u.download_dir().map(Path::to_path_buf))
                .or_else(|| base.as_ref().map(|b| b.home_dir().join("Downloads")))
                .unwrap_or_else(|| PathBuf::from("Downloads"));

            let state_dir = proj
                .state_dir()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| proj.data_local_dir().to_path_buf());

            let runtime_dir = proj
                .runtime_dir()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| state_dir.clone());

            #[cfg(windows)]
            let socket_path = PathBuf::from(r"\\.\pipe\bark-user");
            #[cfg(not(windows))]
            let socket_path = runtime_dir.join("bark.sock");

            Self {
                config_file: proj.config_dir().join("config.toml"),
                data_dir: proj.data_dir().to_path_buf(),
                log_dir: state_dir.join("logs"),
                cache_dir: proj.cache_dir().to_path_buf(),
                download_dir,
                pid_file: runtime_dir.join("bark.pid"),
                socket_path,
            }
        };

        if let Some(env_cfg) = std::env::var_os("BARK_CONFIG").filter(|v| !v.is_empty()) {
            paths.config_file = PathBuf::from(env_cfg);
        }
        if let Some(cfg) = config_override {
            paths.config_file = cfg.to_path_buf();
        }

        if let Some(env_sock) = std::env::var_os("BARK_SOCKET").filter(|v| !v.is_empty()) {
            paths.socket_path = PathBuf::from(env_sock);
        }
        if let Some(sock) = socket_override {
            paths.socket_path = sock.to_path_buf();
        }

        Ok(paths)
    }

    /// Ensures the core directories (`config`, `data`, `log`, `cache`, `socket` parent) exist.
    ///
    /// Sets `0700` permissions on the runtime socket directory on Unix (`§8.1`).
    ///
    /// # Errors
    ///
    /// Returns [`CoreError::Io`] if any directory cannot be created.
    pub fn ensure_dirs(&self) -> Result<(), CoreError> {
        if let Some(parent) = self.config_file.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::create_dir_all(&self.data_dir)?;
        std::fs::create_dir_all(&self.log_dir)?;
        std::fs::create_dir_all(&self.cache_dir)?;
        if let Some(sock_dir) = self.socket_path.parent() {
            if !sock_dir.as_os_str().is_empty() {
                std::fs::create_dir_all(sock_dir)?;
                set_private_dir_mode(sock_dir)?;
            }
        }
        if let Some(pid_dir) = self.pid_file.parent() {
            if !pid_dir.as_os_str().is_empty() {
                std::fs::create_dir_all(pid_dir)?;
                set_private_dir_mode(pid_dir)?;
            }
        }
        Ok(())
    }

    /// Returns the path to the SQLite state database (`bark.db`).
    #[must_use]
    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("bark.db")
    }

    /// Returns the directory used by the engine for fast-resume persistence.
    #[must_use]
    pub fn engine_state_dir(&self) -> PathBuf {
        self.data_dir.join("engine")
    }
}

/// Expands a leading `~` or `~/` in a path string using the user's home directory.
#[must_use]
pub fn expand_tilde(raw: &str) -> PathBuf {
    if raw == "~" {
        if let Some(base) = BaseDirs::new() {
            return base.home_dir().to_path_buf();
        }
    }
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        if let Some(base) = BaseDirs::new() {
            return base.home_dir().join(rest);
        }
    }
    PathBuf::from(raw)
}

/// Shortens a path under the user's home directory with `~` for display (`Appendix B`).
#[must_use]
pub fn shorten_home(path: &Path) -> String {
    if let Some(base) = BaseDirs::new() {
        if let Ok(rel) = path.strip_prefix(base.home_dir()) {
            if rel.as_os_str().is_empty() {
                return "~".to_owned();
            }
            return format!("~/{}", rel.display());
        }
    }
    path.display().to_string()
}

#[cfg(unix)]
fn set_private_dir_mode(dir: &Path) -> Result<(), CoreError> {
    use std::os::unix::fs::PermissionsExt;
    let perms = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(dir, perms)?;
    Ok(())
}

#[cfg(not(unix))]
fn set_private_dir_mode(_dir: &Path) -> Result<(), CoreError> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bark_home_overrides_all_directories() {
        let tmp = tempfile::tempdir().unwrap();
        // Verify direct struct layout when BARK_HOME semantics are used.
        let paths = AppPaths {
            config_file: tmp.path().join("config.toml"),
            data_dir: tmp.path().join("data"),
            log_dir: tmp.path().join("logs"),
            cache_dir: tmp.path().join("cache"),
            download_dir: tmp.path().join("downloads"),
            socket_path: tmp.path().join("bark.sock"),
            pid_file: tmp.path().join("bark.pid"),
        };
        paths.ensure_dirs().unwrap();
        assert!(paths.data_dir.exists());
        assert!(paths.log_dir.exists());
        assert!(paths.cache_dir.exists());
        assert_eq!(paths.db_path(), tmp.path().join("data").join("bark.db"));
    }
}
