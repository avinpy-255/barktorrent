//! OS user-service installation and removal (`bark daemon install|uninstall`, `§5.1`).

use std::path::PathBuf;
use std::process::Command;

use bark_core::CoreError;

/// Outcome of installing or uninstalling the login service.
#[derive(Debug, Clone)]
pub struct ServiceOutcome {
    /// Path to the service definition file.
    pub service_file: PathBuf,
    /// Human-readable status note.
    pub message: String,
}

/// Installs a user login service that runs `bark daemon run`.
pub fn install_service(bark_bin: &std::path::Path) -> Result<ServiceOutcome, CoreError> {
    #[cfg(target_os = "linux")]
    {
        let unit_dir = dirs_config_dir()?.join("systemd/user");
        std::fs::create_dir_all(&unit_dir)?;
        let unit_path = unit_dir.join("bark.service");
        let content = format!(
            "[Unit]\n\
             Description=Bark Torrent Daemon\n\
             After=network-online.target\n\
             Wants=network-online.target\n\n\
             [Service]\n\
             ExecStart={} daemon run\n\
             Restart=on-failure\n\
             RestartSec=5\n\n\
             [Install]\n\
             WantedBy=default.target\n",
            bark_bin.display()
        );
        std::fs::write(&unit_path, content)?;

        let _ = Command::new("systemctl")
            .args(["--user", "daemon-reload"])
            .status();
        let _ = Command::new("systemctl")
            .args(["--user", "enable", "--now", "bark.service"])
            .status();

        Ok(ServiceOutcome {
            service_file: unit_path,
            message: "Installed systemd user unit bark.service".to_owned(),
        })
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| CoreError::Internal("HOME not set".to_owned()))?;
        let agents_dir = home.join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents_dir)?;
        let plist_path = agents_dir.join("org.barktorrent.bark.plist");
        let content = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
               <key>Label</key><string>org.barktorrent.bark</string>\n\
               <key>ProgramArguments</key>\n\
               <array><string>{}</string><string>daemon</string><string>run</string></array>\n\
               <key>RunAtLoad</key><true/>\n\
               <key>KeepAlive</key><true/>\n\
             </dict>\n\
             </plist>\n",
            bark_bin.display()
        );
        std::fs::write(&plist_path, content)?;
        let _ = Command::new("launchctl")
            .args(["load", "-w"])
            .arg(&plist_path)
            .status();

        Ok(ServiceOutcome {
            service_file: plist_path,
            message: "Installed launchd user agent org.barktorrent.bark".to_owned(),
        })
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = bark_bin;
        Err(CoreError::Unsupported(
            "service install is currently implemented for Linux (systemd) and macOS (launchd)"
                .to_owned(),
        ))
    }
}

/// Removes the user login service definition.
pub fn uninstall_service() -> Result<Option<ServiceOutcome>, CoreError> {
    #[cfg(target_os = "linux")]
    {
        let unit_path = dirs_config_dir()?.join("systemd/user/bark.service");
        let _ = Command::new("systemctl")
            .args(["--user", "disable", "--now", "bark.service"])
            .status();
        if unit_path.exists() {
            std::fs::remove_file(&unit_path)?;
            let _ = Command::new("systemctl")
                .args(["--user", "daemon-reload"])
                .status();
            return Ok(Some(ServiceOutcome {
                service_file: unit_path,
                message: "Removed systemd user unit bark.service".to_owned(),
            }));
        }
        Ok(None)
    }

    #[cfg(target_os = "macos")]
    {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| CoreError::Internal("HOME not set".to_owned()))?;
        let plist_path = home.join("Library/LaunchAgents/org.barktorrent.bark.plist");
        if plist_path.exists() {
            let _ = Command::new("launchctl")
                .args(["unload", "-w"])
                .arg(&plist_path)
                .status();
            std::fs::remove_file(&plist_path)?;
            return Ok(Some(ServiceOutcome {
                service_file: plist_path,
                message: "Removed launchd user agent org.barktorrent.bark".to_owned(),
            }));
        }
        Ok(None)
    }

    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(CoreError::Unsupported(
            "service uninstall is currently implemented for Linux and macOS".to_owned(),
        ))
    }
}

#[cfg(target_os = "linux")]
fn dirs_config_dir() -> Result<PathBuf, CoreError> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(xdg));
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| CoreError::Internal("HOME not set".to_owned()))?;
    Ok(home.join(".config"))
}
