//! Application settings and per-user data locations.
//!
//! Settings are stored as JSON in the platform's standard per-user data
//! directory. Phase 1 only persists the theme choice and the last folder;
//! account secrets will live in the OS credential store in Phase 2.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub dark_theme: bool,
    pub last_folder: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            dark_theme: false,
            last_folder: "Inbox".to_string(),
        }
    }
}

impl Settings {
    pub fn path() -> PathBuf {
        data_dir().join("settings.json")
    }

    pub fn load() -> Self {
        fs::read_to_string(Self::path())
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, text);
        }
    }
}

/// Per-user data directory for SparkPC Mail.
///
/// - Windows: `%APPDATA%\SparkPC\Mail`
/// - macOS: `~/Library/Application Support/SparkPC/Mail`
/// - Linux/BSD: `$XDG_CONFIG_HOME/sparkpc-mail` (or `~/.config/sparkpc-mail`)
pub fn data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Some(appdata) = std::env::var_os("APPDATA") {
            return PathBuf::from(appdata).join("SparkPC").join("Mail");
        }
    }

    #[cfg(target_os = "macos")]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("SparkPC")
                .join("Mail");
        }
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("sparkpc-mail");
            }
        }
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(".config").join("sparkpc-mail");
        }
    }

    // Last-resort fallback (for example, unusual embedded environments).
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(".sparkpc-mail")
}
