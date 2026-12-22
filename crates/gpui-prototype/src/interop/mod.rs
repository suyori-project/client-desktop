//! Isolated FFI and GPU interop boundary for `libmpv` and platform zero-copy sharing.

#![deny(unsafe_code)]

#[cfg(target_os = "linux")]
#[path = "linux_bridge.rs"]
pub(crate) mod linux_bridge;
#[cfg(target_os = "linux")]
#[path = "linux_egl.rs"]
pub(crate) mod linux_egl;
#[cfg(target_os = "linux")]
#[path = "linux_egl_api.rs"]
pub(crate) mod linux_egl_api;
#[cfg(target_os = "linux")]
#[path = "linux_egl_dmabuf.rs"]
mod linux_egl_dmabuf;
#[cfg(target_os = "linux")]
#[path = "linux_slots.rs"]
mod linux_slots;
#[cfg(target_os = "linux")]
#[path = "linux_vk.rs"]
pub(crate) mod linux_vk;
#[cfg(target_os = "linux")]
#[path = "linux_vk_opaque.rs"]
pub(crate) mod linux_vk_opaque;
#[path = "mpv_client.rs"]
pub(crate) mod mpv_client;
#[path = "mpv_loader.rs"]
mod mpv_loader;
#[cfg(target_os = "linux")]
#[path = "wayland_handles.rs"]
pub(crate) mod wayland_handles;
#[cfg(target_os = "windows")]
#[path = "windows_d3d11.rs"]
pub(crate) mod windows_d3d11;
