//! Suyori's native GPUI desktop controller, declarative UI, and zero-copy `libmpv` player.

#![deny(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub use suyori_client_core;
pub use suyori_contracts;

pub mod app;
pub mod error;
mod ui;
mod video;

pub use error::DesktopError;
pub use ui::{Settings, run, verify_compositor, verify_relay_session, verify_stream};
