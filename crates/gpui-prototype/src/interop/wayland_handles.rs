//! Raw Wayland window/display handle adapter for wrapping `WgpuRenderer` in the
//! compositor verification harness (`--probe-compositor`).
//!
//! Isolated here so `probe_renderer.rs` remains `#![forbid(unsafe_code)]`.

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};

use crate::mpv::abi::Handle;

/// Owned copy of the native Wayland surface/display handles provided by GPUI's `RendererTarget`.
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
    /// Construct from GPUI's `RendererTarget` handles, requiring a Wayland backend.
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
            "Linux prototype requires a native Wayland surface (never X11 or child windows)"
        );
        Ok(Self { window, display })
    }

    /// Extract the native `wl_display*` pointer for `MPV_RENDER_PARAM_WL_DISPLAY`.
    pub(crate) fn wl_display_ptr(&self) -> Option<Handle> {
        match self.display {
            RawDisplayHandle::Wayland(wl) => Some(wl.display.as_ptr()),
            _ => None,
        }
    }
}

impl HasWindowHandle for WaylandRawHandles {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: The Wayland surface outlives the `WgpuRenderer` constructed from it.
        Ok(unsafe { WindowHandle::borrow_raw(self.window) })
    }
}

impl HasDisplayHandle for WaylandRawHandles {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: The Wayland display connection outlives the `WgpuRenderer` constructed from it.
        Ok(unsafe { DisplayHandle::borrow_raw(self.display) })
    }
}
