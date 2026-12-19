//! Suyori's native desktop controller, window and libmpv player.

#![deny(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub use suyori_client_core;
pub use suyori_contracts;

pub mod app;
pub mod error;
#[path = "video/mpv_render.rs"]
mod mpv_render;
mod video;
mod window;

pub use window::{Settings, run, verify_compositor, verify_stream};

pub use error::DesktopError;
