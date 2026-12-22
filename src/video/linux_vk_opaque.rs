//! Vulkan `OPAQUE_FD` external-memory allocation and zero-copy cross-device import
//! (`VK_KHR_external_memory_fd`) for Linux Wayland interop when DMA-BUF is unavailable.
//!
//! Transitions every newly allocated/imported `VkImage` out of `VK_IMAGE_LAYOUT_UNDEFINED`
//! to `VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL` at ring-slot allocation time before GL Frame 1.

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};

use ash::vk;

use super::linux_vk::{find_device_local_memory, transition_image_from_undefined};
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

/// Exported Vulkan `OPAQUE_FD` texture plus FD(s) for GL import and optional probe capture import.
pub(crate) struct VkOpaqueAlloc {
    pub texture: wgpu::Texture,
    pub gl_fd: OwnedFd,
    pub capture_fd: Option<OwnedFd>,
    pub alloc_size: u64,
}

/// Allocate a Vulkan `OPAQUE_FD` image adopted into `wgpu::Texture` (`Rgba8UnormSrgb`).
pub(crate) fn allocate_vk_opaque_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    export_capture_fd: bool,
) -> Result<VkOpaqueAlloc> {
    // SAFETY: Borrows the Vulkan HAL device to create an exportable `OPAQUE_FD` image
    // and adopt it into a `wgpu::Texture`.
    let hal = unsafe { device.as_hal::<wgpu::hal::vulkan::Api>() }
        .ok_or_else(|| DesktopError::GpuInterop("Vulkan HAL unavailable".into()))?;
    if !hal
        .enabled_device_extensions()
        .contains(&vk::KHR_EXTERNAL_MEMORY_FD_NAME)
    {
        return Err(DesktopError::GpuInterop(
            "VK_KHR_external_memory_fd not enabled on GPUI device".into(),
        ));
    }

    let instance = hal.shared_instance().raw_instance();
    let physical = hal.raw_physical_device();
    let raw = hal.raw_device();

    let mut ext_info = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
    let img_info = opaque_image_info(width, height, &mut ext_info);

    // SAFETY: Creates the Vulkan image, allocates dedicated exportable memory, transitions it
    // out of `UNDEFINED` before GL Frame 1, exports opaque FD(s), and hands ownership to `wgpu`.
    unsafe {
        let image = raw
            .create_image(&img_info, None)
            .map_err(|e| DesktopError::GpuInterop(format!("vkCreateImage(opaque): {e:?}")))?;
        let req = raw.get_image_memory_requirements(image);
        let mem_type = find_device_local_memory(instance, physical, req.memory_type_bits)
            .ok_or_else(|| {
                raw.destroy_image(image, None);
                DesktopError::GpuInterop("no matching Vulkan memory type for OPAQUE_FD".into())
            })?;
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut export = vk::ExportMemoryAllocateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
        let alloc_info = vk::MemoryAllocateInfo::default()
            .push_next(&mut export)
            .push_next(&mut dedicated)
            .allocation_size(req.size)
            .memory_type_index(mem_type);
        let memory = match raw.allocate_memory(&alloc_info, None) {
            Ok(m) => m,
            Err(e) => {
                raw.destroy_image(image, None);
                return Err(DesktopError::GpuInterop(format!(
                    "vkAllocateMemory(opaque): {e:?}"
                )));
            }
        };
        if let Err(e) = raw.bind_image_memory(image, memory, 0) {
            raw.free_memory(memory, None);
            raw.destroy_image(image, None);
            return Err(DesktopError::GpuInterop(format!(
                "vkBindImageMemory(opaque): {e:?}"
            )));
        }

        if let Err(err) =
            transition_image_from_undefined(raw, hal.raw_queue(), hal.queue_family_index(), image)
        {
            raw.free_memory(memory, None);
            raw.destroy_image(image, None);
            return Err(err);
        }

        let fd_ext = ash::khr::external_memory_fd::Device::new(instance, raw);
        let fd_info = vk::MemoryGetFdInfoKHR::default()
            .memory(memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
        let gl_fd = match fd_ext.get_memory_fd(&fd_info) {
            Ok(fd) => OwnedFd::from_raw_fd(fd),
            Err(e) => {
                raw.free_memory(memory, None);
                raw.destroy_image(image, None);
                return Err(DesktopError::GpuInterop(format!(
                    "vkGetMemoryFdKHR(opaque): {e:?}"
                )));
            }
        };
        let capture_fd = if export_capture_fd {
            match fd_ext.get_memory_fd(&fd_info) {
                Ok(fd) => Some(OwnedFd::from_raw_fd(fd)),
                Err(e) => {
                    raw.free_memory(memory, None);
                    raw.destroy_image(image, None);
                    return Err(DesktopError::GpuInterop(format!(
                        "vkGetMemoryFdKHR(opaque-capture): {e:?}"
                    )));
                }
            }
        } else {
            None
        };

        let raw_device_owned = raw.clone();
        let hal_tex = wrap_hal_texture(
            &hal,
            raw_device_owned,
            image,
            memory,
            width,
            height,
            "suyori_mpv_opaque_fd",
        );
        drop(hal);
        let texture = create_wgpu_texture(device, hal_tex, width, height, "suyori_mpv_opaque_fd");
        Ok(VkOpaqueAlloc {
            texture,
            gl_fd,
            capture_fd,
            alloc_size: req.size,
        })
    }
}

/// Import an exported Vulkan `OPAQUE_FD` onto a second same-GPU `wgpu::Device` (zero-copy).
///
/// Used only in `--probe-compositor` mode so `WgpuHeadlessRenderer` samples the exact same
/// GPU-resident Vulkan memory that `WgpuRenderer` presents to the Wayland compositor.
pub(crate) fn import_vk_opaque_texture(
    device: &wgpu::Device,
    fd: OwnedFd,
    alloc_size: u64,
    width: u32,
    height: u32,
) -> Result<wgpu::Texture> {
    // SAFETY: Borrows the Vulkan HAL device to import `fd` into a zero-copy `wgpu::Texture`.
    let hal = unsafe { device.as_hal::<wgpu::hal::vulkan::Api>() }
        .ok_or_else(|| DesktopError::GpuInterop("Vulkan HAL unavailable for capture".into()))?;
    if !hal
        .enabled_device_extensions()
        .contains(&vk::KHR_EXTERNAL_MEMORY_FD_NAME)
    {
        return Err(DesktopError::GpuInterop(
            "VK_KHR_external_memory_fd not enabled on capture device".into(),
        ));
    }

    let instance = hal.shared_instance().raw_instance();
    let physical = hal.raw_physical_device();
    let raw = hal.raw_device();

    let mut ext_info = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
    let img_info = opaque_image_info(width, height, &mut ext_info);

    // SAFETY: `vkAllocateMemory` with `ImportMemoryFdInfoKHR` takes ownership of `raw_fd` on
    // success; on failure we close `raw_fd` cleanly.
    unsafe {
        let image = raw.create_image(&img_info, None).map_err(|e| {
            DesktopError::GpuInterop(format!("vkCreateImage(opaque-import): {e:?}"))
        })?;
        let req = raw.get_image_memory_requirements(image);
        let mem_type = find_device_local_memory(instance, physical, req.memory_type_bits)
            .ok_or_else(|| {
                raw.destroy_image(image, None);
                DesktopError::GpuInterop(
                    "no matching Vulkan memory type for OPAQUE_FD import".into(),
                )
            })?;

        let raw_fd = fd.into_raw_fd();
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut import_fd = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD)
            .fd(raw_fd);
        let alloc_info = vk::MemoryAllocateInfo::default()
            .push_next(&mut import_fd)
            .push_next(&mut dedicated)
            .allocation_size(alloc_size.max(req.size))
            .memory_type_index(mem_type);
        let memory = match raw.allocate_memory(&alloc_info, None) {
            Ok(m) => m,
            Err(e) => {
                libc::close(raw_fd);
                raw.destroy_image(image, None);
                return Err(DesktopError::GpuInterop(format!(
                    "vkAllocateMemory(opaque-import): {e:?}"
                )));
            }
        };
        if let Err(e) = raw.bind_image_memory(image, memory, 0) {
            raw.free_memory(memory, None);
            raw.destroy_image(image, None);
            return Err(DesktopError::GpuInterop(format!(
                "vkBindImageMemory(opaque-import): {e:?}"
            )));
        }

        if let Err(err) =
            transition_image_from_undefined(raw, hal.raw_queue(), hal.queue_family_index(), image)
        {
            raw.free_memory(memory, None);
            raw.destroy_image(image, None);
            return Err(err);
        }

        let raw_device_owned = raw.clone();
        let hal_tex = wrap_hal_texture(
            &hal,
            raw_device_owned,
            image,
            memory,
            width,
            height,
            "suyori_mpv_opaque_fd_capture",
        );
        drop(hal);
        Ok(create_wgpu_texture(
            device,
            hal_tex,
            width,
            height,
            "suyori_mpv_opaque_fd_capture",
        ))
    }
}

fn opaque_image_info<'a>(
    width: u32,
    height: u32,
    ext_info: &'a mut vk::ExternalMemoryImageCreateInfo<'a>,
) -> vk::ImageCreateInfo<'a> {
    vk::ImageCreateInfo::default()
        .push_next(ext_info)
        .flags(vk::ImageCreateFlags::MUTABLE_FORMAT)
        .image_type(vk::ImageType::TYPE_2D)
        .format(vk::Format::R8G8B8A8_UNORM)
        .extent(vk::Extent3D {
            width,
            height,
            depth: 1,
        })
        .mip_levels(1)
        .array_layers(1)
        .samples(vk::SampleCountFlags::TYPE_1)
        .tiling(vk::ImageTiling::OPTIMAL)
        .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED)
}

#[allow(clippy::too_many_arguments)]
unsafe fn wrap_hal_texture(
    hal: &wgpu::hal::vulkan::Device,
    raw_device_owned: ash::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
    width: u32,
    height: u32,
    label: &'static str,
) -> wgpu::hal::vulkan::Texture {
    let drop_callback = Box::new(move || {
        // SAFETY: Invoked once `wgpu` completes all GPU work referencing this texture.
        unsafe {
            raw_device_owned.destroy_image(image, None);
            raw_device_owned.free_memory(memory, None);
        }
    });
    let hal_desc = wgpu::hal::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUses::RESOURCE,
        memory_flags: wgpu::hal::MemoryFlags::empty(),
        view_formats: vec![],
    };
    // SAFETY: `image` is a valid dedicated-memory Vulkan 2D image owned by `drop_callback`.
    unsafe {
        hal.texture_from_raw(
            image,
            &hal_desc,
            Some(drop_callback),
            wgpu::hal::vulkan::TextureMemory::External,
        )
    }
}

unsafe fn create_wgpu_texture(
    device: &wgpu::Device,
    hal_tex: wgpu::hal::vulkan::Texture,
    width: u32,
    height: u32,
    label: &'static str,
) -> wgpu::Texture {
    let wgpu_desc = wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    };
    // SAFETY: `hal_tex` was just constructed on `device`'s underlying Vulkan HAL device.
    unsafe {
        device.create_texture_from_hal::<wgpu::hal::vulkan::Api>(
            hal_tex,
            &wgpu_desc,
            wgpu::TextureUses::RESOURCE,
        )
    }
}
