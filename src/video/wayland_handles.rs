//! Wayland raw handle wrapper and Linux `eventfd` sync helpers.

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};

use super::abi::Handle;
use crate::DesktopError;

/// Owned copy of raw Wayland window/display handles for `WgpuRenderer::new` / `recover`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct WaylandRawHandles {
    window: RawWindowHandle,
    display: RawDisplayHandle,
}

// SAFETY: Wayland `wl_surface` and `wl_display` pointers outlive the renderer bound to
// the window, matching the guarantee made by `gpui_wgpu`'s `RawWindowHandles`.
unsafe impl Send for WaylandRawHandles {}
// SAFETY: Read-only native handle container; matches `gpui_wgpu::platform_renderer`.
unsafe impl Sync for WaylandRawHandles {}

impl WaylandRawHandles {
    /// Extract raw window and display handles from GPUI's `RendererTarget`.
    pub(crate) fn from_raw(
        window: Option<RawWindowHandle>,
        display: Option<RawDisplayHandle>,
    ) -> anyhow::Result<Self> {
        let window =
            window.ok_or_else(|| anyhow::anyhow!("renderer target missing window handle"))?;
        let display =
            display.ok_or_else(|| anyhow::anyhow!("renderer target missing display handle"))?;
        anyhow::ensure!(
            matches!(window, RawWindowHandle::Wayland(_))
                && matches!(display, RawDisplayHandle::Wayland(_)),
            "Linux desktop compositor probe requires a native Wayland surface"
        );
        Ok(Self { window, display })
    }

    /// Return the raw `wl_display*` pointer when backed by Wayland.
    pub(crate) fn wl_display_ptr(&self) -> Option<Handle> {
        match self.display {
            RawDisplayHandle::Wayland(handle) => Some(handle.display.as_ptr()),
            _ => None,
        }
    }
}

impl HasWindowHandle for WaylandRawHandles {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: Valid for the lifetime of the GPUI Wayland window being constructed/recovered.
        Ok(unsafe { WindowHandle::borrow_raw(self.window) })
    }
}

impl HasDisplayHandle for WaylandRawHandles {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: Valid for the lifetime of the GPUI Wayland connection.
        Ok(unsafe { DisplayHandle::borrow_raw(self.display) })
    }
}

/// Create a non-blocking, close-on-exec Linux `eventfd` used as a DMA-BUF release fence.
pub(crate) fn create_release_eventfd() -> Result<OwnedFd, DesktopError> {
    // SAFETY: `eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC)` returns a new owned fd or -1.
    let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
    if fd < 0 {
        return Err(DesktopError::GpuInterop(format!(
            "eventfd failed: {}",
            std::io::Error::last_os_error()
        )));
    }
    // SAFETY: `fd` is a newly created valid file descriptor.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Wait up to `timeout_ms` for a DMA-BUF release `eventfd` to signal and drain its counter.
///
/// Returns `true` if the release was observed, or `false` on timeout (never deadlocks).
pub(crate) fn wait_release_eventfd(fd: &OwnedFd, timeout_ms: i32) -> bool {
    let mut pfd = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `pfd` points to a single valid `pollfd` describing `fd`.
    let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
        let mut counter: u64 = 0;
        // SAFETY: Drains the 8-byte counter from the non-blocking `eventfd`.
        let _ = unsafe {
            libc::read(
                fd.as_raw_fd(),
                std::ptr::addr_of_mut!(counter).cast(),
                std::mem::size_of::<u64>(),
            )
        };
        return true;
    }
    false
}
