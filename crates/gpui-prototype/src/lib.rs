//! Zero-copy GPUI + `libmpv` GPU composition prototype for Linux Wayland and Windows.
//!
//! Validates seamless GPU-resident `libmpv` playback (`vo=libmpv`, zero child windows,
//! zero per-frame CPU pixel readbacks) composited directly inside GPUI's scene graph
//! beneath native alpha-blended GPUI overlays.

#![deny(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod error;
mod interop;
mod mpv;
mod player;
mod probe;
mod probe_pixels;
#[cfg(target_os = "linux")]
mod probe_renderer;
mod ui;

pub use error::PrototypeError;
pub use probe::Evidence;
pub use ui::{run_player, verify_compositor};
