//! Vulkan external-memory helpers (`VK_EXT_external_memory_dma_buf`) and physical
//! device inspection backing Linux zero-copy interop with `libmpv`.
//!
//! All `unsafe` Vulkan FFI calls are isolated to this module and `linux_vk_opaque.rs`.

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use std::ffi::CStr;
use std::os::fd::{FromRawFd, OwnedFd};

use ash::vk;

use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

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
    let hal = unsafe { device.as_hal::<wgpu::hal::vulkan::Api>() }
        .ok_or_else(|| DesktopError::GpuInterop("GPUI renderer is not backed by Vulkan".into()))?;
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
        .ok_or_else(|| DesktopError::GpuInterop("Vulkan HAL unavailable".into()))?;
    let exts = hal.enabled_device_extensions();
    if !exts.contains(&vk::KHR_EXTERNAL_MEMORY_FD_NAME)
        || !exts.contains(&vk::EXT_EXTERNAL_MEMORY_DMA_BUF_NAME)
        || !exts.contains(&vk::EXT_IMAGE_DRM_FORMAT_MODIFIER_NAME)
    {
        return Err(DesktopError::GpuInterop(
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
            .map_err(|e| DesktopError::GpuInterop(format!("vkCreateImage(dmabuf): {e:?}")))?;
        let req = raw.get_image_memory_requirements(image);
        let mem_type = find_device_local_memory(instance, physical, req.memory_type_bits)
            .ok_or_else(|| {
                raw.destroy_image(image, None);
                DesktopError::GpuInterop("no matching Vulkan memory type for DMA-BUF".into())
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
                return Err(DesktopError::GpuInterop(format!(
                    "vkAllocateMemory(dmabuf): {e:?}"
                )));
            }
        };
        if let Err(e) = raw.bind_image_memory(image, memory, 0) {
            raw.free_memory(memory, None);
            raw.destroy_image(image, None);
            return Err(DesktopError::GpuInterop(format!(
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
                return Err(DesktopError::GpuInterop(format!(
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

pub(super) fn find_device_local_memory(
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

/// Transition a newly bound `VkImage` out of `VK_IMAGE_LAYOUT_UNDEFINED` to
/// `VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL` before OpenGL renders Frame 1.
pub(super) unsafe fn transition_image_from_undefined(
    raw: &ash::Device,
    queue: vk::Queue,
    queue_family_index: u32,
    image: vk::Image,
) -> Result<()> {
    let pool_info = vk::CommandPoolCreateInfo::default()
        .flags(vk::CommandPoolCreateFlags::TRANSIENT)
        .queue_family_index(queue_family_index);
    // SAFETY: Caller supplies a valid device, queue, and newly bound `VkImage`.
    unsafe {
        let pool = raw.create_command_pool(&pool_info, None).map_err(|e| {
            DesktopError::GpuInterop(format!("vkCreateCommandPool(transition): {e:?}"))
        })?;
        let alloc_info = vk::CommandBufferAllocateInfo::default()
            .command_pool(pool)
            .level(vk::CommandBufferLevel::PRIMARY)
            .command_buffer_count(1);
        let cmd_bufs = match raw.allocate_command_buffers(&alloc_info) {
            Ok(b) => b,
            Err(e) => {
                raw.destroy_command_pool(pool, None);
                return Err(DesktopError::GpuInterop(format!(
                    "vkAllocateCommandBuffers(transition): {e:?}"
                )));
            }
        };
        let cmd = cmd_bufs[0];
        let begin_info = vk::CommandBufferBeginInfo::default()
            .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        let barrier = vk::ImageMemoryBarrier::default()
            .old_layout(vk::ImageLayout::UNDEFINED)
            .new_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image)
            .subresource_range(vk::ImageSubresourceRange {
                aspect_mask: vk::ImageAspectFlags::COLOR,
                base_mip_level: 0,
                level_count: 1,
                base_array_layer: 0,
                layer_count: 1,
            })
            .src_access_mask(vk::AccessFlags::empty())
            .dst_access_mask(vk::AccessFlags::SHADER_READ);

        let record_res = (|| -> std::result::Result<(), vk::Result> {
            raw.begin_command_buffer(cmd, &begin_info)?;
            raw.cmd_pipeline_barrier(
                cmd,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::FRAGMENT_SHADER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
            raw.end_command_buffer(cmd)?;
            let fence = raw.create_fence(&vk::FenceCreateInfo::default(), None)?;
            let bufs = [cmd];
            let submit = vk::SubmitInfo::default().command_buffers(&bufs);
            let sub_res = raw.queue_submit(queue, &[submit], fence);
            if sub_res.is_ok() {
                let _ = raw.wait_for_fences(&[fence], true, 2_000_000_000);
            }
            raw.destroy_fence(fence, None);
            sub_res
        })();

        raw.destroy_command_pool(pool, None);
        record_res.map_err(|e| {
            DesktopError::GpuInterop(format!("VkImage layout transition failed: {e:?}"))
        })
    }
}
