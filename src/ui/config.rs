//! Local user configuration persisted under the platform config directory.
//!
//! Remembers the last connected Suyori server address and optional fixed OIDC
//! loopback callback port.

#![forbid(unsafe_code)]

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::DesktopError;
use crate::app::{OIDC_LOOPBACK_PORT_ENV, resolve_loopback_port, validate_loopback_port};

/// Persisted desktop client preferences (never stores credentials or tokens).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct DesktopConfig {
    /// Last connected HTTPS Suyori server address.
    pub server_url: Option<String>,
    /// Optional fixed unprivileged loopback port (`1024..=65535`) for OIDC sign-in callbacks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oidc_loopback_port: Option<u16>,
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

    /// Read and validate `oidc_loopback_port` from disk if present, rejecting
    /// out-of-range, privileged, or non-integer values.
    pub(crate) fn load_oidc_loopback_port() -> Result<Option<u16>, DesktopError> {
        let Some(path) = config_path() else {
            return Ok(None);
        };
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Ok(None);
        };
        parse_oidc_loopback_port_json(&raw)
    }

    /// Persist the remembered server address cleanly to disk while preserving other fields.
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
        let mut cfg = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| {
                serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&raw).ok()
            })
            .unwrap_or_default();
        cfg.insert(
            "server_url".to_owned(),
            serde_json::Value::String(trimmed.to_owned()),
        );
        if let Ok(json) = serde_json::to_string_pretty(&cfg) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// Resolve the effective fixed OIDC loopback port from `SUYORI_OIDC_LOOPBACK_PORT`,
/// an explicit override, or `config.json`.
pub(crate) fn resolve_effective_oidc_port(
    override_port: Option<u16>,
) -> Result<Option<u16>, DesktopError> {
    let env_raw = match std::env::var(OIDC_LOOPBACK_PORT_ENV) {
        Ok(val) => Some(val),
        Err(std::env::VarError::NotPresent) => None,
        Err(std::env::VarError::NotUnicode(_)) => {
            return Err(DesktopError::Auth(format!(
                "Invalid sign-in port in {OIDC_LOOPBACK_PORT_ENV}. Use a port between 1024 and 65535."
            )));
        }
    };
    if env_raw.as_deref().is_some_and(|s| !s.trim().is_empty()) {
        return resolve_loopback_port(env_raw.as_deref(), None);
    }
    if let Some(port) = override_port {
        return validate_loopback_port(port).map(Some);
    }
    DesktopConfig::load_oidc_loopback_port()
}

pub(crate) fn parse_oidc_loopback_port_json(raw: &str) -> Result<Option<u16>, DesktopError> {
    let Ok(value) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Ok(None);
    };
    match value.get("oidc_loopback_port") {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::Number(n)) => n
            .as_u64()
            .and_then(|v| u16::try_from(v).ok())
            .ok_or_else(|| {
                DesktopError::Auth(format!(
                    "Invalid sign-in port {n}. Use a port between 1024 and 65535."
                ))
            })
            .and_then(validate_loopback_port)
            .map(Some),
        Some(other) => Err(DesktopError::Auth(format!(
            "Invalid sign-in port {other}. Use a port between 1024 and 65535."
        ))),
    }
}

fn config_path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("suyori-desktop").join("config.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_oidc_loopback_port_from_json() {
        assert_eq!(parse_oidc_loopback_port_json("{}").ok().flatten(), None);
        assert_eq!(
            parse_oidc_loopback_port_json(r#"{"oidc_loopback_port": null}"#)
                .ok()
                .flatten(),
            None
        );
        assert_eq!(
            parse_oidc_loopback_port_json(r#"{"oidc_loopback_port": 8765}"#)
                .ok()
                .flatten(),
            Some(8765)
        );
        for raw in [
            r#"{"oidc_loopback_port": 0}"#,
            r#"{"oidc_loopback_port": 80}"#,
            r#"{"oidc_loopback_port": 1023}"#,
            r#"{"oidc_loopback_port": 65536}"#,
            r#"{"oidc_loopback_port": -1}"#,
            r#"{"oidc_loopback_port": "8765"}"#,
        ] {
            let err = parse_oidc_loopback_port_json(raw).expect_err("must reject invalid port");
            assert!(
                err.to_string().contains("1024") && err.to_string().contains("65535"),
                "unexpected error for {raw}: {err}"
            );
        }
    }
}
