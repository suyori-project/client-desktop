//! Zero-copy Linux Wayland GPU bridge between `libmpv` (`MPV_RENDER_API_TYPE_OPENGL`)
//! and GPUI's Vulkan `wgpu` compositor (`DmaBufHandle` / `WgpuImportedTexture`).
//!
//! Zero per-frame CPU pixel readbacks exist in this bridge; if no zero-copy GPU
//! sharing path succeeds, initialization fails closed with `DesktopError::GpuInterop`.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::ffi::CStr;
use std::sync::Arc;

use gpui::{DmaBufCapabilities, DmaBufHandle, ImportedTextureHandle};

use super::abi::Handle;
use super::linux_egl::EglContextHandle;
use super::linux_egl_api::GL_RGBA8;
use super::linux_slots::{RingSlot, allocate_egl_export_ring, destroy_slot_list};
use super::linux_vk::inspect_vulkan_device;
use super::linux_vk_rings::{allocate_vk_dmabuf_ring, allocate_vk_opaque_ring};
use super::mpv_client::MpvClient;
use super::probe_renderer::ProbeRendererMetrics;
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

/// GPU-resident frame output ready to be composited into GPUI's scene pass.
pub(crate) enum LinuxFrame {
    /// Device-independent DMA-BUF composited via `GpuCanvasContext::paint_surface`.
    DmaBuf(DmaBufHandle),
    /// Same-device `wgpu::TextureView` composited via `GpuCanvasContext::paint_texture`.
    ImportedTexture(ImportedTextureHandle),
}

/// Zero-copy `libmpv` -> GPUI Vulkan interop bridge for Linux Wayland.
pub(crate) struct LinuxBridge {
    device: Arc<wgpu::Device>,
    egl: EglContextHandle,
    adapter_name: String,
    transport_name: &'static str,
    capabilities: Option<DmaBufCapabilities>,
    probe_metrics: Option<ProbeRendererMetrics>,
    size: [u32; 2],
    slots: Vec<RingSlot>,
    current: usize,
}

impl LinuxBridge {
    /// Inspect GPUI's Vulkan device, open a matching offscreen EGL context, and attach `libmpv`.
    pub(crate) fn new(
        device: Arc<wgpu::Device>,
        mpv: &mut MpvClient,
        wl_display: Option<Handle>,
        probe_metrics: Option<ProbeRendererMetrics>,
    ) -> Result<Self> {
        let (adapter_name, is_cpu, render_node) = inspect_vulkan_device(&device)?;
        let capabilities = gpui_wgpu::dmabuf_capabilities(&device);
        let egl = EglContextHandle::open(is_cpu, render_node.as_deref())?;
        egl.make_current()?;
        egl.prepare_mpv_state();

        let resolver = |name: &CStr| egl.gl_proc_address(name);
        mpv.init_opengl_render(&resolver, if is_cpu { None } else { wl_display })?;

        Ok(Self {
            device,
            egl,
            adapter_name,
            transport_name: "wayland-dmabuf-pending",
            capabilities,
            probe_metrics,
            size: [0, 0],
            slots: Vec::new(),
            current: 0,
        })
    }

    /// Return `true` if this bridge is bound to the exact same `wgpu::Device` instance.
    pub(crate) fn matches_device(&self, current: &Arc<wgpu::Device>) -> bool {
        Arc::ptr_eq(&self.device, current)
    }

    /// Physical GPU / renderer identity reported for verification evidence and Stats for Nerds.
    pub(crate) fn adapter_name(&self) -> String {
        format!("{} (GL: {})", self.adapter_name, self.egl.renderer_name())
    }

    /// Zero-copy GPU transport actively used for video frames.
    pub(crate) fn transport(&self) -> &'static str {
        self.transport_name
    }

    /// Render any updated `libmpv` frame into the GPU-resident ring and return the active handle.
    pub(crate) fn draw(
        &mut self,
        mpv: &MpvClient,
        width: u32,
        height: u32,
    ) -> Result<(LinuxFrame, bool)> {
        let width = width.max(1);
        let height = height.max(1);
        self.egl.make_current()?;

        let resized = self.size != [width, height] || self.slots.is_empty();
        if resized {
            self.reallocate_ring(width, height)?;
        }

        let changed = mpv.update_frame();
        let acquire_fence = if changed || resized {
            self.current = (self.current + 1) % self.slots.len();
            let slot = &mut self.slots[self.current];
            slot.wait_before_write();
            let fbo = slot.fbo;
            let want_fence = slot.supports_native_fence();
            self.egl.prepare_mpv_state();
            // `flip_y = false`: OpenGL FBO row 0 maps directly to Vulkan/DMA-BUF UV top edge.
            mpv.render_opengl_fbo(
                fbo as i32,
                width as i32,
                height as i32,
                GL_RGBA8 as i32,
                false,
            )?;
            self.egl.finish_frame(want_fence)
        } else {
            None
        };

        Ok((self.slots[self.current].as_frame(acquire_fence), changed))
    }

    /// Explicitly release `libmpv`'s render context while this EGL context is still current.
    pub(crate) fn shutdown(&mut self, mpv: &mut MpvClient) {
        if self.egl.make_current().is_ok() {
            self.egl.prepare_mpv_state();
            mpv.free_render_context();
            self.clear_slots();
        } else {
            mpv.free_render_context();
        }
    }

    fn reallocate_ring(&mut self, width: u32, height: u32) -> Result<()> {
        self.clear_slots();
        let caps = self.capabilities.as_ref();
        let metrics = self.probe_metrics.as_ref();

        match allocate_egl_export_ring(&self.egl, &self.device, caps, metrics, width, height) {
            Ok(slots) => {
                self.slots = slots;
                self.size = [width, height];
                self.current = 0;
                self.transport_name = "wayland-egl-dmabuf";
                Ok(())
            }
            Err(err_egl) => {
                match allocate_vk_dmabuf_ring(&self.egl, &self.device, caps, metrics, width, height)
                {
                    Ok(slots) => {
                        self.slots = slots;
                        self.size = [width, height];
                        self.current = 0;
                        self.transport_name = "wayland-vk-dmabuf";
                        Ok(())
                    }
                    Err(err_vk_dmabuf) => {
                        match allocate_vk_opaque_ring(
                            &self.egl,
                            &self.device,
                            metrics,
                            width,
                            height,
                        ) {
                            Ok(slots) => {
                                self.slots = slots;
                                self.size = [width, height];
                                self.current = 0;
                                self.transport_name = "wayland-vk-gl-opaque-fd";
                                Ok(())
                            }
                            Err(err_opaque) => Err(DesktopError::GpuInterop(format!(
                                "all zero-copy Linux GPU paths failed (refusing CPU readback): \
                             egl-dmabuf={err_egl}; vk-dmabuf={err_vk_dmabuf}; vk-opaque={err_opaque}"
                            ))),
                        }
                    }
                }
            }
        }
    }

    fn clear_slots(&mut self) {
        let slots = std::mem::take(&mut self.slots);
        destroy_slot_list(&self.egl, &self.device, self.probe_metrics.as_ref(), slots);
        self.size = [0, 0];
        self.current = 0;
    }
}

impl Drop for LinuxBridge {
    fn drop(&mut self) {
        if self.egl.make_current().is_ok() {
            self.clear_slots();
        }
    }
}
