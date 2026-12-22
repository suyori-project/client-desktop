//! Typed error definitions for the GPUI + libmpv prototype.

#![forbid(unsafe_code)]

use thiserror::Error;

/// Errors produced by the GPUI + libmpv zero-copy composition prototype.
#[derive(Debug, Error)]
pub enum PrototypeError {
    /// Failed to load, configure, or control the `libmpv` runtime.
    #[error("libmpv error: {0}")]
    Mpv(String),
    /// Zero-copy GPU interop could not be established or sustained (fails closed).
    #[error("zero-copy GPU interop error: {0}")]
    GpuInterop(String),
    /// GPUI windowing, renderer, or compositor verification failed.
    #[error("compositor error: {0}")]
    Compositor(String),
    /// Filesystem or operating-system I/O error.
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
