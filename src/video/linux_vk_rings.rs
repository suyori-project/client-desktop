//! Vulkan-allocated ring-slot helpers (`wayland-vk-dmabuf` and `wayland-vk-gl-opaque-fd`).

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::os::fd::{AsRawFd, IntoRawFd};
use std::sync::Arc;

use gpui::{DmaBufCapabilities, DmaBufHandle, SurfaceFormatKind};
use gpui_wgpu::ImportedTextureExt as _;

use super::linux_egl::EglContextHandle;
use super::linux_egl_dmabuf::DmaBufImportDesc;
use super::linux_slots::{
    DRM_FORMAT_ABGR8888, RingSlot, SLOTS, SlotBacking, build_dmabuf_handle, destroy_slot_list,
};
use super::linux_vk::{allocate_vk_dmabuf_image, destroy_vk_image_mem};
use super::linux_vk_opaque::{allocate_vk_opaque_texture, import_vk_opaque_texture};
use super::probe_renderer::ProbeRendererMetrics;
use super::wayland_handles::create_release_eventfd;
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

pub(super) fn allocate_vk_dmabuf_ring(
    egl: &EglContextHandle,
    device: &wgpu::Device,
    capabilities: Option<&DmaBufCapabilities>,
    probe_metrics: Option<&ProbeRendererMetrics>,
    width: u32,
    height: u32,
) -> Result<Vec<RingSlot>> {
    let candidates = candidate_rgba_modifiers(capabilities)?;
    let mut last_err = DesktopError::GpuInterop("no importable RGBA8 DRM modifiers".into());

    // Try tiled modifiers first (required for GL FBO rendering on NVIDIA), then LINEAR.
    for modifier in candidates {
        match allocate_vk_dmabuf_ring_with_modifier(
            egl,
            device,
            probe_metrics,
            width,
            height,
            modifier,
        ) {
            Ok(slots) => return Ok(slots),
            Err(err) => last_err = err,
        }
    }
    Err(last_err)
}

fn allocate_vk_dmabuf_ring_with_modifier(
    egl: &EglContextHandle,
    device: &wgpu::Device,
    probe_metrics: Option<&ProbeRendererMetrics>,
    width: u32,
    height: u32,
    modifier: u64,
) -> Result<Vec<RingSlot>> {
    let mut slots = Vec::with_capacity(SLOTS);
    for _ in 0..SLOTS {
        let alloc = match allocate_vk_dmabuf_image(device, width, height, modifier) {
            Ok(a) => a,
            Err(err) => {
                destroy_slot_list(egl, device, probe_metrics, slots);
                return Err(err);
            }
        };
        let imported = egl.import_dmabuf_fbo(&DmaBufImportDesc {
            fd: alloc.fd.as_raw_fd(),
            width,
            height,
            fourcc: DRM_FORMAT_ABGR8888,
            modifier: alloc.modifier,
            stride: alloc.stride,
            offset: alloc.offset,
        });
        match imported {
            Ok((egl_image, tex, fbo)) => {
                let release_fd = match create_release_eventfd() {
                    Ok(fd) => Arc::new(fd),
                    Err(err) => {
                        egl.destroy_slot(fbo, tex, Some(egl_image), None);
                        destroy_vk_image_mem(device, alloc.image, alloc.memory);
                        destroy_slot_list(egl, device, probe_metrics, slots);
                        return Err(err);
                    }
                };
                let handle = build_dmabuf_handle(
                    width,
                    height,
                    SurfaceFormatKind::rgba8(),
                    alloc.modifier,
                    alloc.fd,
                    alloc.offset,
                    alloc.stride,
                );
                slots.push(RingSlot {
                    tex,
                    fbo,
                    backing: SlotBacking::VkDmaBuf {
                        egl_image,
                        vk_image: alloc.image,
                        vk_memory: alloc.memory,
                        handle,
                        release_fd,
                        in_flight: false,
                    },
                });
            }
            Err(err) => {
                destroy_vk_image_mem(device, alloc.image, alloc.memory);
                destroy_slot_list(egl, device, probe_metrics, slots);
                return Err(err);
            }
        }
    }
    Ok(slots)
}

pub(super) fn allocate_vk_opaque_ring(
    egl: &EglContextHandle,
    device: &wgpu::Device,
    probe_metrics: Option<&ProbeRendererMetrics>,
    width: u32,
    height: u32,
) -> Result<Vec<RingSlot>> {
    let capture_device = probe_metrics.and_then(ProbeRendererMetrics::capture_device);
    let mut slots = Vec::with_capacity(SLOTS);
    for _ in 0..SLOTS {
        let alloc =
            match allocate_vk_opaque_texture(device, width, height, capture_device.is_some()) {
                Ok(v) => v,
                Err(err) => {
                    destroy_slot_list(egl, device, probe_metrics, slots);
                    return Err(err);
                }
            };
        let handle = match alloc
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default())
            .to_imported_handle()
        {
            Ok(h) => h,
            Err(err) => {
                destroy_slot_list(egl, device, probe_metrics, slots);
                return Err(DesktopError::GpuInterop(err.to_string()));
            }
        };

        let capture_texture = match (&capture_device, alloc.capture_fd) {
            (Some(cap_dev), Some(cap_fd)) => {
                match import_vk_opaque_texture(cap_dev, cap_fd, alloc.alloc_size, width, height) {
                    Ok(tex) => Some(tex),
                    Err(err) => {
                        destroy_slot_list(egl, device, probe_metrics, slots);
                        return Err(err);
                    }
                }
            }
            _ => None,
        };

        let raw_gl_fd = alloc.gl_fd.into_raw_fd();
        match egl.import_opaque_fd_fbo(raw_gl_fd, alloc.alloc_size, width, height) {
            Ok((mem_obj, tex, fbo)) => {
                if let (Some(metrics), Some(cap_tex)) = (probe_metrics, &capture_texture)
                    && let Ok(cap_handle) = cap_tex
                        .create_view(&wgpu::TextureViewDescriptor::default())
                        .to_imported_handle()
                {
                    metrics.register_capture_texture(&handle, cap_handle);
                }
                slots.push(RingSlot {
                    tex,
                    fbo,
                    backing: SlotBacking::VkOpaqueFd {
                        mem_obj,
                        _texture: alloc.texture,
                        _capture_texture: capture_texture,
                        handle,
                    },
                });
            }
            Err(err) => {
                destroy_slot_list(egl, device, probe_metrics, slots);
                return Err(err);
            }
        }
    }
    Ok(slots)
}

fn candidate_rgba_modifiers(capabilities: Option<&DmaBufCapabilities>) -> Result<Vec<u64>> {
    let caps = capabilities
        .ok_or_else(|| DesktopError::GpuInterop("no Vulkan DMA-BUF capabilities".into()))?;
    let rgba = caps
        .formats()
        .iter()
        .find(|entry| entry.format == SurfaceFormatKind::rgba8())
        .ok_or_else(|| {
            DesktopError::GpuInterop("Vulkan device has no RGBA8 DMA-BUF format".into())
        })?;
    let mut ordered: Vec<u64> = rgba
        .modifiers
        .iter()
        .copied()
        .filter(|&m| m != DmaBufHandle::LINEAR)
        .collect();
    if rgba.modifiers.contains(&DmaBufHandle::LINEAR) {
        ordered.push(DmaBufHandle::LINEAR);
    }
    if ordered.is_empty() {
        return Err(DesktopError::GpuInterop(
            "no importable RGBA8 DRM modifiers".into(),
        ));
    }
    Ok(ordered)
}
