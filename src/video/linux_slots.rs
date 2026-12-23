//! GPU-resident triple-buffered ring-slot types and Tier 1 EGL DMA-BUF allocator
//! with explicit `acquire_fence` + `release` `eventfd` synchronization.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::ffi::c_uint;
use std::os::fd::OwnedFd;
use std::sync::Arc;

use ash::vk;
use gpui::{
    ChromaReconstruction, DmaBufCapabilities, DmaBufHandle, DmaBufPlane, ImportedTextureHandle,
    SurfaceFormatKind, TransferFunction, YuvColorSpace,
};

use super::linux_bridge::LinuxFrame;
use super::linux_egl::EglContextHandle;
use super::linux_egl_api::EglImage;
use super::linux_vk::destroy_vk_image_mem;
use super::probe_renderer::ProbeRendererMetrics;
use super::wayland_handles::{create_release_eventfd, wait_release_eventfd};
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

/// Triple-buffered ring avoids producer/consumer stalls with explicit release signaling.
pub(super) const SLOTS: usize = 3;
const RELEASE_WAIT_TIMEOUT_MS: i32 = 33;
pub(super) const DRM_FORMAT_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");
const DRM_FORMAT_XBGR8888: u32 = u32::from_le_bytes(*b"XB24");
const DRM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const DRM_FORMAT_XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

pub(super) enum SlotBacking {
    EglExport {
        egl_image: EglImage,
        handle: DmaBufHandle,
        release_fd: Arc<OwnedFd>,
        in_flight: bool,
    },
    VkDmaBuf {
        egl_image: EglImage,
        vk_image: vk::Image,
        vk_memory: vk::DeviceMemory,
        handle: DmaBufHandle,
        release_fd: Arc<OwnedFd>,
        in_flight: bool,
    },
    VkOpaqueFd {
        mem_obj: c_uint,
        _texture: wgpu::Texture,
        _capture_texture: Option<wgpu::Texture>,
        handle: ImportedTextureHandle,
    },
}

pub(super) struct RingSlot {
    pub tex: c_uint,
    pub fbo: c_uint,
    pub backing: SlotBacking,
}

impl RingSlot {
    pub(super) fn supports_native_fence(&self) -> bool {
        matches!(
            self.backing,
            SlotBacking::EglExport { .. } | SlotBacking::VkDmaBuf { .. }
        )
    }

    /// Wait for GPUI's previous GPU submission to release this DMA-BUF slot before overwriting.
    pub(super) fn wait_before_write(&mut self) {
        match &mut self.backing {
            SlotBacking::EglExport {
                release_fd,
                in_flight,
                ..
            }
            | SlotBacking::VkDmaBuf {
                release_fd,
                in_flight,
                ..
            } => {
                if *in_flight {
                    let _ = wait_release_eventfd(release_fd, RELEASE_WAIT_TIMEOUT_MS);
                    *in_flight = false;
                }
            }
            SlotBacking::VkOpaqueFd { .. } => {}
        }
    }

    /// Produce a GPUI frame handle, attaching the optional explicit `acquire_fence` and `release`.
    pub(super) fn as_frame(&mut self, acquire_fence: Option<OwnedFd>) -> LinuxFrame {
        let fence = acquire_fence.map(Arc::new);
        match &mut self.backing {
            SlotBacking::EglExport {
                handle,
                release_fd,
                in_flight,
                ..
            }
            | SlotBacking::VkDmaBuf {
                handle,
                release_fd,
                in_flight,
                ..
            } => {
                let mut cloned = handle.clone();
                cloned.acquire_fence = fence;
                cloned.release = Some(release_fd.clone());
                *in_flight = true;
                LinuxFrame::DmaBuf(cloned)
            }
            SlotBacking::VkOpaqueFd { handle, .. } => LinuxFrame::ImportedTexture(handle.clone()),
        }
    }
}

pub(super) fn allocate_egl_export_ring(
    egl: &EglContextHandle,
    device: &wgpu::Device,
    capabilities: Option<&DmaBufCapabilities>,
    probe_metrics: Option<&ProbeRendererMetrics>,
    width: u32,
    height: u32,
) -> Result<Vec<RingSlot>> {
    let mut slots = Vec::with_capacity(SLOTS);
    for _ in 0..SLOTS {
        let (tex, fbo) = egl.create_rgba_fbo(width, height)?;
        let exported = match egl.export_dmabuf(tex) {
            Ok(exp) => exp,
            Err(err) => {
                egl.destroy_slot(fbo, tex, None, None);
                destroy_slot_list(egl, device, probe_metrics, slots);
                return Err(err);
            }
        };
        let format = match fourcc_to_surface_format(exported.fourcc) {
            Some(fmt) => fmt,
            None => {
                egl.destroy_slot(fbo, tex, Some(exported.egl_image), None);
                destroy_slot_list(egl, device, probe_metrics, slots);
                return Err(DesktopError::GpuInterop(format!(
                    "unsupported exported DRM fourcc {:#x}",
                    exported.fourcc
                )));
            }
        };
        if exported.modifier == DRM_FORMAT_MOD_INVALID
            || !supports_dmabuf(capabilities, format, exported.modifier)
        {
            egl.destroy_slot(fbo, tex, Some(exported.egl_image), None);
            destroy_slot_list(egl, device, probe_metrics, slots);
            return Err(DesktopError::GpuInterop(format!(
                "exported modifier {:#x} is not directly importable by GPUI's Vulkan device",
                exported.modifier
            )));
        }
        let release_fd = match create_release_eventfd() {
            Ok(fd) => Arc::new(fd),
            Err(err) => {
                egl.destroy_slot(fbo, tex, Some(exported.egl_image), None);
                destroy_slot_list(egl, device, probe_metrics, slots);
                return Err(err);
            }
        };
        let handle = build_dmabuf_handle(
            width,
            height,
            format,
            exported.modifier,
            exported.fd,
            exported.offset,
            exported.stride,
        );
        slots.push(RingSlot {
            tex,
            fbo,
            backing: SlotBacking::EglExport {
                egl_image: exported.egl_image,
                handle,
                release_fd,
                in_flight: false,
            },
        });
    }
    Ok(slots)
}

pub(super) fn destroy_slot_list(
    egl: &EglContextHandle,
    device: &wgpu::Device,
    probe_metrics: Option<&ProbeRendererMetrics>,
    slots: Vec<RingSlot>,
) {
    for slot in slots {
        match slot.backing {
            SlotBacking::EglExport { egl_image, .. } => {
                egl.destroy_slot(slot.fbo, slot.tex, Some(egl_image), None);
            }
            SlotBacking::VkDmaBuf {
                egl_image,
                vk_image,
                vk_memory,
                ..
            } => {
                egl.destroy_slot(slot.fbo, slot.tex, Some(egl_image), None);
                destroy_vk_image_mem(device, vk_image, vk_memory);
            }
            SlotBacking::VkOpaqueFd {
                mem_obj, handle, ..
            } => {
                if let Some(metrics) = probe_metrics {
                    metrics.unregister_capture_texture(&handle);
                }
                egl.destroy_slot(slot.fbo, slot.tex, None, Some(mem_obj));
            }
        }
    }
}

fn supports_dmabuf(
    capabilities: Option<&DmaBufCapabilities>,
    format: SurfaceFormatKind,
    modifier: u64,
) -> bool {
    let Some(caps) = capabilities else {
        return false;
    };
    caps.formats()
        .iter()
        .any(|entry| entry.format == format && entry.modifiers.contains(&modifier))
}

fn fourcc_to_surface_format(fourcc: u32) -> Option<SurfaceFormatKind> {
    match fourcc {
        DRM_FORMAT_ABGR8888 | DRM_FORMAT_XBGR8888 => Some(SurfaceFormatKind::rgba8()),
        DRM_FORMAT_ARGB8888 | DRM_FORMAT_XRGB8888 => Some(SurfaceFormatKind::bgra8()),
        _ => None,
    }
}

pub(super) fn build_dmabuf_handle(
    width: u32,
    height: u32,
    format: SurfaceFormatKind,
    modifier: u64,
    fd: OwnedFd,
    offset: u64,
    stride: u32,
) -> DmaBufHandle {
    let mut handle = DmaBufHandle::new(
        width,
        height,
        format,
        modifier,
        [DmaBufPlane::new(fd, offset, stride)],
        None,
    );
    handle.transfer = TransferFunction::Srgb;
    handle.color_space = YuvColorSpace::BT709_LIMITED;
    handle.chroma = ChromaReconstruction::Bilinear;
    handle
}
