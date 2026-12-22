//! GPU-resident double-buffered ring-slot allocators for Linux Wayland zero-copy interop.

#![cfg(target_os = "linux")]
#![forbid(unsafe_code)]

use std::ffi::c_uint;
use std::os::fd::{AsRawFd, IntoRawFd, OwnedFd};

use ash::vk;
use gpui::{
    ChromaReconstruction, DmaBufCapabilities, DmaBufHandle, DmaBufPlane, ImportedTextureHandle,
    SurfaceFormatKind, TransferFunction, YuvColorSpace,
};
use gpui_wgpu::ImportedTextureExt as _;

use crate::PrototypeError;
use crate::interop::linux_bridge::LinuxFrame;
use crate::interop::linux_egl::EglContextHandle;
use crate::interop::linux_egl_api::EglImage;
use crate::interop::linux_egl_dmabuf::DmaBufImportDesc;
use crate::interop::linux_vk::{allocate_vk_dmabuf_image, destroy_vk_image_mem};
use crate::interop::linux_vk_opaque::{allocate_vk_opaque_texture, import_vk_opaque_texture};
use crate::probe_renderer::ProbeRendererMetrics;

type Result<T> = std::result::Result<T, PrototypeError>;

const SLOTS: usize = 2;
const DRM_FORMAT_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");
const DRM_FORMAT_XBGR8888: u32 = u32::from_le_bytes(*b"XB24");
const DRM_FORMAT_ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const DRM_FORMAT_XRGB8888: u32 = u32::from_le_bytes(*b"XR24");
const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;

pub(super) enum SlotBacking {
    EglExport {
        egl_image: EglImage,
        handle: DmaBufHandle,
    },
    VkDmaBuf {
        egl_image: EglImage,
        vk_image: vk::Image,
        vk_memory: vk::DeviceMemory,
        handle: DmaBufHandle,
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
    pub(super) fn to_frame(&self) -> LinuxFrame {
        match &self.backing {
            SlotBacking::EglExport { handle, .. } | SlotBacking::VkDmaBuf { handle, .. } => {
                LinuxFrame::DmaBuf(handle.clone())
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
                return Err(PrototypeError::GpuInterop(format!(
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
            return Err(PrototypeError::GpuInterop(format!(
                "exported modifier {:#x} is not directly importable by GPUI's Vulkan device",
                exported.modifier
            )));
        }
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
            },
        });
    }
    Ok(slots)
}

pub(super) fn allocate_vk_dmabuf_ring(
    egl: &EglContextHandle,
    device: &wgpu::Device,
    capabilities: Option<&DmaBufCapabilities>,
    probe_metrics: Option<&ProbeRendererMetrics>,
    width: u32,
    height: u32,
) -> Result<Vec<RingSlot>> {
    let candidates = candidate_rgba_modifiers(capabilities)?;
    let mut last_err = PrototypeError::GpuInterop("no importable RGBA8 DRM modifiers".into());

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
                return Err(PrototypeError::GpuInterop(err.to_string()));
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

fn candidate_rgba_modifiers(capabilities: Option<&DmaBufCapabilities>) -> Result<Vec<u64>> {
    let caps = capabilities
        .ok_or_else(|| PrototypeError::GpuInterop("no Vulkan DMA-BUF capabilities".into()))?;
    let rgba = caps
        .formats()
        .iter()
        .find(|entry| entry.format == SurfaceFormatKind::rgba8())
        .ok_or_else(|| {
            PrototypeError::GpuInterop("Vulkan device has no RGBA8 DMA-BUF format".into())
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
        return Err(PrototypeError::GpuInterop(
            "no importable RGBA8 DRM modifiers".into(),
        ));
    }
    Ok(ordered)
}

fn fourcc_to_surface_format(fourcc: u32) -> Option<SurfaceFormatKind> {
    match fourcc {
        DRM_FORMAT_ABGR8888 | DRM_FORMAT_XBGR8888 => Some(SurfaceFormatKind::rgba8()),
        DRM_FORMAT_ARGB8888 | DRM_FORMAT_XRGB8888 => Some(SurfaceFormatKind::bgra8()),
        _ => None,
    }
}

fn build_dmabuf_handle(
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
