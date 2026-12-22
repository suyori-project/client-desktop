//! Vulkan external-memory helpers (`VK_EXT_external_memory_dma_buf` and
//! `VK_KHR_external_memory_fd`) backing Linux zero-copy interop with `libmpv`.
//!
//! All `unsafe` Vulkan FFI calls are isolated to this module.

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use std::ffi::CStr;
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};

use ash::vk;

use crate::PrototypeError;

type Result<T> = std::result::Result<T, PrototypeError>;

/// Vulkan DMA-BUF image + dedicated memory + exported FD and subresource layout.
pub(crate) struct VkDmaBufAlloc {
    pub image: vk::Image,
    pub memory: vk::DeviceMemory,
    pub fd: OwnedFd,
    pub modifier: u64,
    pub stride: u32,
    pub offset: u64,
}

/// Inspect GPUI's Vulkan physical device for name, software status, and DRM render node.
pub(crate) fn inspect_vulkan_device(
    device: &wgpu::Device,
) -> Result<(String, bool, Option<String>)> {
    // SAFETY: Borrows the Vulkan HAL device for read-only physical device property queries.
    let hal = unsafe { device.as_hal::<wgpu::hal::vulkan::Api>() }.ok_or_else(|| {
        PrototypeError::GpuInterop("GPUI renderer is not backed by Vulkan".into())
    })?;
    let instance = hal.shared_instance().raw_instance();
    let physical = hal.raw_physical_device();
    // SAFETY: Read-only Vulkan physical device property queries.
    unsafe {
        let props = instance.get_physical_device_properties(physical);
        let name = CStr::from_ptr(props.device_name.as_ptr())
            .to_string_lossy()
            .into_owned();
        let is_cpu = props.device_type == vk::PhysicalDeviceType::CPU;

        let mut drm = vk::PhysicalDeviceDrmPropertiesEXT::default();
        let mut props2 = vk::PhysicalDeviceProperties2::default().push_next(&mut drm);
        instance.get_physical_device_properties2(physical, &mut props2);
        let render_node =
            (drm.has_render != 0).then(|| format!("/dev/dri/renderD{}", drm.render_minor));
        Ok((name, is_cpu, render_node))
    }
}

/// Allocate an explicit-modifier Vulkan image exported as a DMA-BUF FD.
pub(crate) fn allocate_vk_dmabuf_image(
    device: &wgpu::Device,
    width: u32,
    height: u32,
    modifier: u64,
) -> Result<VkDmaBufAlloc> {
    // SAFETY: Borrows the Vulkan HAL device to allocate an exportable DMA-BUF image.
    let hal = unsafe { device.as_hal::<wgpu::hal::vulkan::Api>() }
        .ok_or_else(|| PrototypeError::GpuInterop("Vulkan HAL unavailable".into()))?;
    let exts = hal.enabled_device_extensions();
    if !exts.contains(&vk::KHR_EXTERNAL_MEMORY_FD_NAME)
        || !exts.contains(&vk::EXT_EXTERNAL_MEMORY_DMA_BUF_NAME)
        || !exts.contains(&vk::EXT_IMAGE_DRM_FORMAT_MODIFIER_NAME)
    {
        return Err(PrototypeError::GpuInterop(
            "Vulkan device missing DMA-BUF export extensions".into(),
        ));
    }

    let instance = hal.shared_instance().raw_instance();
    let physical = hal.raw_physical_device();
    let raw = hal.raw_device();
    let modifiers = [modifier];
    let mut mod_list =
        vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&modifiers);
    let mut ext_info = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let img_info = vk::ImageCreateInfo::default()
        .push_next(&mut ext_info)
        .push_next(&mut mod_list)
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
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(vk::ImageUsageFlags::SAMPLED | vk::ImageUsageFlags::COLOR_ATTACHMENT)
        .sharing_mode(vk::SharingMode::EXCLUSIVE)
        .initial_layout(vk::ImageLayout::UNDEFINED);

    // SAFETY: All `pNext` structs live on the stack across `create_image` and `allocate_memory`.
    unsafe {
        let image = raw
            .create_image(&img_info, None)
            .map_err(|e| PrototypeError::GpuInterop(format!("vkCreateImage(dmabuf): {e:?}")))?;
        let req = raw.get_image_memory_requirements(image);
        let mem_type = find_device_local_memory(instance, physical, req.memory_type_bits)
            .ok_or_else(|| {
                raw.destroy_image(image, None);
                PrototypeError::GpuInterop("no matching Vulkan memory type for DMA-BUF".into())
            })?;
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut export = vk::ExportMemoryAllocateInfo::default()
            .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let alloc_info = vk::MemoryAllocateInfo::default()
            .push_next(&mut export)
            .push_next(&mut dedicated)
            .allocation_size(req.size)
            .memory_type_index(mem_type);
        let memory = match raw.allocate_memory(&alloc_info, None) {
            Ok(m) => m,
            Err(e) => {
                raw.destroy_image(image, None);
                return Err(PrototypeError::GpuInterop(format!(
                    "vkAllocateMemory(dmabuf): {e:?}"
                )));
            }
        };
        if let Err(e) = raw.bind_image_memory(image, memory, 0) {
            raw.free_memory(memory, None);
            raw.destroy_image(image, None);
            return Err(PrototypeError::GpuInterop(format!(
                "vkBindImageMemory(dmabuf): {e:?}"
            )));
        }

        let layout = raw.get_image_subresource_layout(
            image,
            vk::ImageSubresource {
                aspect_mask: vk::ImageAspectFlags::MEMORY_PLANE_0_EXT,
                mip_level: 0,
                array_layer: 0,
            },
        );
        let mod_ext = ash::ext::image_drm_format_modifier::Device::new(instance, raw);
        let mut chosen_mod = vk::ImageDrmFormatModifierPropertiesEXT::default();
        let actual_mod = mod_ext
            .get_image_drm_format_modifier_properties(image, &mut chosen_mod)
            .map(|()| chosen_mod.drm_format_modifier)
            .unwrap_or(modifier);

        let fd_ext = ash::khr::external_memory_fd::Device::new(instance, raw);
        let fd_info = vk::MemoryGetFdInfoKHR::default()
            .memory(memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let raw_fd = match fd_ext.get_memory_fd(&fd_info) {
            Ok(fd) => fd,
            Err(e) => {
                raw.free_memory(memory, None);
                raw.destroy_image(image, None);
                return Err(PrototypeError::GpuInterop(format!(
                    "vkGetMemoryFdKHR(dmabuf): {e:?}"
                )));
            }
        };

        Ok(VkDmaBufAlloc {
            image,
            memory,
            fd: OwnedFd::from_raw_fd(raw_fd),
            modifier: actual_mod,
            stride: layout.row_pitch as u32,
            offset: layout.offset,
        })
    }
}

/// Allocate a Vulkan `OPAQUE_FD` image adopted into `wgpu::Texture` (`Rgba8UnormSrgb`).
pub(crate) fn allocate_vk_opaque_texture(
    device: &wgpu::Device,
    width: u32,
    height: u32,
) -> Result<(wgpu::Texture, i32, u64)> {
    // SAFETY: Borrows the Vulkan HAL device to create an exportable `OPAQUE_FD` image
    // and adopt it into a `wgpu::Texture`.
    let hal = unsafe { device.as_hal::<wgpu::hal::vulkan::Api>() }
        .ok_or_else(|| PrototypeError::GpuInterop("Vulkan HAL unavailable".into()))?;
    if !hal
        .enabled_device_extensions()
        .contains(&vk::KHR_EXTERNAL_MEMORY_FD_NAME)
    {
        return Err(PrototypeError::GpuInterop(
            "VK_KHR_external_memory_fd not enabled on GPUI device".into(),
        ));
    }

    let instance = hal.shared_instance().raw_instance();
    let physical = hal.raw_physical_device();
    let raw = hal.raw_device();

    let mut ext_info = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
    let img_info = vk::ImageCreateInfo::default()
        .push_next(&mut ext_info)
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
        .initial_layout(vk::ImageLayout::UNDEFINED);

    // SAFETY: Creates the Vulkan image, allocates dedicated exportable memory, exports an
    // opaque FD, and transfers Vulkan resource ownership into `wgpu::Texture`'s drop callback.
    unsafe {
        let image = raw
            .create_image(&img_info, None)
            .map_err(|e| PrototypeError::GpuInterop(format!("vkCreateImage(opaque): {e:?}")))?;
        let req = raw.get_image_memory_requirements(image);
        let mem_type = find_device_local_memory(instance, physical, req.memory_type_bits)
            .ok_or_else(|| {
                raw.destroy_image(image, None);
                PrototypeError::GpuInterop("no matching Vulkan memory type for OPAQUE_FD".into())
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
                return Err(PrototypeError::GpuInterop(format!(
                    "vkAllocateMemory(opaque): {e:?}"
                )));
            }
        };
        if let Err(e) = raw.bind_image_memory(image, memory, 0) {
            raw.free_memory(memory, None);
            raw.destroy_image(image, None);
            return Err(PrototypeError::GpuInterop(format!(
                "vkBindImageMemory(opaque): {e:?}"
            )));
        }

        let fd_ext = ash::khr::external_memory_fd::Device::new(instance, raw);
        let fd_info = vk::MemoryGetFdInfoKHR::default()
            .memory(memory)
            .handle_type(vk::ExternalMemoryHandleTypeFlags::OPAQUE_FD);
        let raw_fd = match fd_ext.get_memory_fd(&fd_info) {
            Ok(fd) => fd,
            Err(e) => {
                raw.free_memory(memory, None);
                raw.destroy_image(image, None);
                return Err(PrototypeError::GpuInterop(format!(
                    "vkGetMemoryFdKHR(opaque): {e:?}"
                )));
            }
        };
        let owned_fd = OwnedFd::from_raw_fd(raw_fd);

        let raw_device_owned = raw.clone();
        let drop_callback = Box::new(move || {
            // SAFETY: Invoked once `wgpu` completes all GPU work referencing this texture.
            raw_device_owned.destroy_image(image, None);
            raw_device_owned.free_memory(memory, None);
        });
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let hal_desc = wgpu::hal::TextureDescriptor {
            label: Some("suyori_mpv_opaque_fd"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUses::RESOURCE,
            memory_flags: wgpu::hal::MemoryFlags::empty(),
            view_formats: vec![],
        };
        let hal_tex = hal.texture_from_raw(
            image,
            &hal_desc,
            Some(drop_callback),
            wgpu::hal::vulkan::TextureMemory::External,
        );
        drop(hal);

        let wgpu_desc = wgpu::TextureDescriptor {
            label: Some("suyori_mpv_opaque_fd"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        };
        let texture = device.create_texture_from_hal::<wgpu::hal::vulkan::Api>(
            hal_tex,
            &wgpu_desc,
            wgpu::TextureUses::RESOURCE,
        );
        Ok((texture, owned_fd.into_raw_fd(), req.size))
    }
}

/// Destroy caller-owned Vulkan image and memory after GL/EGL resources are released.
pub(crate) fn destroy_vk_image_mem(
    device: &wgpu::Device,
    image: vk::Image,
    memory: vk::DeviceMemory,
) {
    // SAFETY: Caller has already destroyed the corresponding EGL/GL import referencing `memory`.
    if let Some(hal) = unsafe { device.as_hal::<wgpu::hal::vulkan::Api>() } {
        let raw = hal.raw_device();
        unsafe {
            raw.destroy_image(image, None);
            raw.free_memory(memory, None);
        }
    }
}

fn find_device_local_memory(
    instance: &ash::Instance,
    physical: vk::PhysicalDevice,
    type_bits: u32,
) -> Option<u32> {
    // SAFETY: Read-only Vulkan memory property query.
    let props = unsafe { instance.get_physical_device_memory_properties(physical) };
    (0..props.memory_type_count).find(|&i| {
        (type_bits & (1u32 << i)) != 0
            && props.memory_types[i as usize]
                .property_flags
                .contains(vk::MemoryPropertyFlags::DEVICE_LOCAL)
    })
}
