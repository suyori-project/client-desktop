//! Zero-copy `libmpv` video engine and compositor verification modules.
//!
//! All `unsafe` C-ABI FFI and GPU interop calls are strictly isolated to
//! `mpv_loader`, `mpv_client`, `linux_egl*`, `linux_vk*`, `wayland_handles`,
//! and `windows_d3d11`. Every other module enforces `#![deny(unsafe_code)]`.

#![deny(unsafe_code)]

pub(crate) mod abi;
#[cfg(target_os = "linux")]
pub(crate) mod linux_bridge;
#[cfg(target_os = "linux")]
pub(crate) mod linux_egl;
#[cfg(target_os = "linux")]
pub(crate) mod linux_egl_api;
#[cfg(target_os = "linux")]
pub(crate) mod linux_egl_dmabuf;
#[cfg(target_os = "linux")]
pub(crate) mod linux_slots;
#[cfg(target_os = "linux")]
pub(crate) mod linux_vk;
#[cfg(target_os = "linux")]
pub(crate) mod linux_vk_opaque;
#[cfg(target_os = "linux")]
pub(crate) mod linux_vk_rings;
pub(crate) mod mpv_client;
pub(crate) mod mpv_loader;
pub(crate) mod mpv_render;
pub(crate) mod player;
pub(crate) mod probe;
pub(crate) mod probe_pixels;
#[cfg(target_os = "linux")]
pub(crate) mod probe_renderer;
pub(crate) mod relay_fonts;
pub(crate) mod state;
#[cfg(target_os = "linux")]
pub(crate) mod wayland_handles;
#[cfg(target_os = "windows")]
pub(crate) mod windows_d3d11;

pub(crate) use player::{VideoPlayer, VideoSource};
pub(crate) use probe::{Evidence, INITIAL_SIZE, Probe, ProbeAction, RESIZED_SIZE};
#[cfg(target_os = "linux")]
pub(crate) use probe_renderer::{ProbeRendererMetrics, ProbeWaylandRendererFactory};
pub(crate) use relay_fonts::stage_relay_fonts;
pub(crate) use state::{MpvState, MpvTrack, MpvTrackKind, format_mpv_alang};
