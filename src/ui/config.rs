//! Local user configuration persisted under the platform config directory.
//!
//! Remembers the last connected Suyori server address so desktop users only enter it once.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Persisted desktop client preferences (never stores credentials or tokens).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct DesktopConfig {
    /// Last connected HTTPS Suyori server address.
    pub server_url: Option<String>,
}

impl DesktopConfig {
    /// Load saved config from disk, returning defaults if absent or unreadable.
    pub(crate) fn load() -> Self {
        let Some(path) = config_path() else {
            return Self::default();
        };
        std::fs::read_to_string(path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    /// Persist the remembered server address cleanly to disk.
    pub(crate) fn save_server_url(server_url: &str) {
        let trimmed = server_url.trim();
        if trimmed.is_empty() {
            return;
        }
        let Some(path) = config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let cfg = Self {
            server_url: Some(trimmed.to_owned()),
        };
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let _ = std::fs::write(path, json);
        }
    }
}

fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("suyori-desktop").join("config.json"))
}
