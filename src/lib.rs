//! Pure-Rust native desktop client library for Suyori.
//!
//! `suyori-desktop` layers a seamless GPU-composited `libmpv` video pipeline (ADR-0002) and full
//! desktop application controller on top of [`suyori_client_core`] and [`suyori_contracts`]:
//!
//! - [`video::compositor`] — Scene-graph video texture composition targeting Wayland
//!   DMA-BUF/EGL/`wgpu` and Windows D3D11/OpenGL with zero child-window (`HWND`/`XID`) hacks.
//! - [`video::mpv_render`] — Dynamic `libmpv` C render-API loader (`libmpv.so.2` / `mpv-2.dll`)
//!   with explicit safe fallback for headless probing and CI.
//! - [`app`] — Desktop controller orchestrating OIDC PKCE loopback and Device Code sign-in,
//!   profile selection, server-evaluated shelves, 6-status library updates with offline queue
//!   persistence, playback with skip-segment triggers, and Watch Together clock synchronization.

#![deny(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub use suyori_client_core;
pub use suyori_contracts;

pub mod app;
pub mod error;
pub mod video;

pub use error::DesktopError;
