//! Unified error types for `suyori-desktop`.

#![forbid(unsafe_code)]

use suyori_client_core::ClientCoreError;
use thiserror::Error;

/// Unified error type returned by Suyori Desktop operations.
#[derive(Debug, Error)]
pub enum DesktopError {
    /// Error propagated from `suyori-client-core`.
    #[error(transparent)]
    ClientCore(#[from] ClientCoreError),

    /// ConnectRPC API call returned an error.
    #[error("RPC call `{method}` failed: {message}")]
    Rpc {
        /// RPC service and method label.
        method: &'static str,
        /// Human-readable diagnostic message.
        message: String,
    },

    /// Seamless video compositor invariant or frame upload failure.
    #[error("compositor error: {0}")]
    Compositor(String),

    /// Zero-copy GPU interop initialization or frame sharing failure.
    #[error("GPU interop error: {0}")]
    GpuInterop(String),

    /// Dynamic `libmpv` loader or playback adapter error.
    #[error("libmpv render error: {0}")]
    Mpv(String),

    /// OIDC loopback listener or authentication state mismatch.
    #[error("authentication error: {0}")]
    Auth(String),

    /// Missing active profile, session, or playback state required by an action.
    #[error("invalid application state: {0}")]
    InvalidState(String),

    /// Local filesystem or network I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}
