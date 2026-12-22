//! EGL/OpenGL FBO, DMA-BUF export/import, and Vulkan opaque-FD import operations
//! for [`EglContextHandle`].

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use std::ffi::{c_int, c_uint, c_void};
use std::os::fd::{FromRawFd, OwnedFd};
use std::ptr;

use super::linux_egl::EglContextHandle;
use super::linux_egl_api::*;
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

/// Exported single-plane DMA-BUF descriptor from `EGL_MESA_image_dma_buf_export`.
pub(crate) struct ExportedDmaBuf {
    pub egl_image: EglImage,
    pub fd: OwnedFd,
    pub fourcc: u32,
    pub modifier: u64,
    pub stride: u32,
    pub offset: u64,
}

/// Parameters required to import an existing single-plane DMA-BUF into an EGL/GL FBO.
pub(crate) struct DmaBufImportDesc {
    pub fd: c_int,
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub stride: u32,
    pub offset: u64,
}

impl EglContextHandle {
    /// Allocate a `GL_RGBA8` texture and complete framebuffer of `width x height`.
    pub(crate) fn create_rgba_fbo(&self, width: u32, height: u32) -> Result<(c_uint, c_uint)> {
        self.clear_gl_errors();
        let (mut tex, mut fbo) = (0u32, 0u32);
        // SAFETY: Context is current; allocates GL texture storage and attaches to FBO.
        unsafe {
            (self.gl.gen_textures)(1, &mut tex);
            (self.gl.bind_texture)(GL_TEXTURE_2D, tex);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (self.gl.tex_image_2d)(
                GL_TEXTURE_2D,
                0,
                GL_RGBA8 as c_int,
                width as c_int,
                height as c_int,
                0,
                GL_RGBA,
                GL_UNSIGNED_BYTE,
                ptr::null(),
            );
            (self.gl.bind_texture)(GL_TEXTURE_2D, 0);

            (self.gl.gen_framebuffers)(1, &mut fbo);
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
            (self.gl.framebuffer_texture_2d)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                tex,
                0,
            );
            let status = (self.gl.check_framebuffer_status)(GL_FRAMEBUFFER);
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            if status != GL_FRAMEBUFFER_COMPLETE || (self.gl.get_error)() != 0 {
                (self.gl.delete_framebuffers)(1, &fbo);
                (self.gl.delete_textures)(1, &tex);
                return Err(DesktopError::GpuInterop(format!(
                    "GL framebuffer incomplete (status={status:#x})"
                )));
            }
        }
        Ok((tex, fbo))
    }

    /// Export a GL 2D texture as a single-plane DMA-BUF via `EGL_MESA_image_dma_buf_export`.
    pub(crate) fn export_dmabuf(&self, texture: c_uint) -> Result<ExportedDmaBuf> {
        let (Some(create_img), Some(destroy_img), Some(query), Some(export)) = (
            self.egl.create_image_khr,
            self.egl.destroy_image_khr,
            self.egl.export_dmabuf_query,
            self.egl.export_dmabuf,
        ) else {
            return Err(DesktopError::GpuInterop(
                "EGL_MESA_image_dma_buf_export unavailable".into(),
            ));
        };

        // SAFETY: `texture` is a valid GL_TEXTURE_2D in `self.context`.
        let egl_image = unsafe {
            create_img(
                self.display,
                self.context,
                EGL_GL_TEXTURE_2D_KHR,
                texture as usize as *mut c_void,
                ptr::null(),
            )
        };
        if egl_image.is_null() {
            return Err(DesktopError::GpuInterop(format!(
                "eglCreateImageKHR failed ({:#x})",
                // SAFETY: Queries thread-local EGL error state.
                unsafe { (self.egl.get_error)() }
            )));
        }

        let (mut fourcc, mut num_planes) = (0 as c_int, 0 as c_int);
        let mut modifiers = [0u64; 4];
        // SAFETY: Queries plane count, DRM fourcc, and modifiers of `egl_image`.
        let queried = unsafe {
            query(
                self.display,
                egl_image,
                &mut fourcc,
                &mut num_planes,
                modifiers.as_mut_ptr(),
            )
        };
        if queried != EGL_TRUE || num_planes != 1 {
            // SAFETY: Releases `egl_image` on error.
            unsafe { destroy_img(self.display, egl_image) };
            return Err(DesktopError::GpuInterop(format!(
                "eglExportDMABUFImageQueryMESA unsupported (ok={queried}, planes={num_planes})"
            )));
        }

        let mut fds = [-1 as c_int; 4];
        let mut strides = [0 as c_int; 4];
        let mut offsets = [0 as c_int; 4];
        // SAFETY: Exports single-plane DMA-BUF FD, stride, and offset.
        let exported = unsafe {
            export(
                self.display,
                egl_image,
                fds.as_mut_ptr(),
                strides.as_mut_ptr(),
                offsets.as_mut_ptr(),
            )
        };
        if exported != EGL_TRUE || fds[0] < 0 || strides[0] <= 0 || offsets[0] < 0 {
            for fd in fds.into_iter().filter(|&fd| fd >= 0) {
                // SAFETY: Closes any partially exported file descriptors.
                unsafe { libc::close(fd) };
            }
            // SAFETY: Releases `egl_image` on error.
            unsafe { destroy_img(self.display, egl_image) };
            return Err(DesktopError::GpuInterop(
                "eglExportDMABUFImageMESA failed".into(),
            ));
        }

        // SAFETY: `fds[0]` is a newly exported owned file descriptor returned by EGL.
        let fd = unsafe { OwnedFd::from_raw_fd(fds[0]) };
        Ok(ExportedDmaBuf {
            egl_image,
            fd,
            fourcc: fourcc as u32,
            modifier: modifiers[0],
            stride: strides[0] as u32,
            offset: offsets[0] as u64,
        })
    }

    /// Import an existing single-plane DMA-BUF FD into an EGLImage + GL texture + FBO.
    pub(crate) fn import_dmabuf_fbo(
        &self,
        desc: &DmaBufImportDesc,
    ) -> Result<(EglImage, c_uint, c_uint)> {
        self.clear_gl_errors();
        let (Some(create_img), Some(destroy_img), Some(bind_egl_tex)) = (
            self.egl.create_image_khr,
            self.egl.destroy_image_khr,
            self.gl.egl_image_target_texture_2d,
        ) else {
            return Err(DesktopError::GpuInterop(
                "EGL_EXT_image_dma_buf_import / GL_OES_EGL_image unavailable".into(),
            ));
        };

        let attrs = [
            EGL_WIDTH,
            desc.width as c_int,
            EGL_HEIGHT,
            desc.height as c_int,
            EGL_LINUX_DRM_FOURCC_EXT,
            desc.fourcc as c_int,
            EGL_DMA_BUF_PLANE0_FD_EXT,
            desc.fd,
            EGL_DMA_BUF_PLANE0_OFFSET_EXT,
            desc.offset as c_int,
            EGL_DMA_BUF_PLANE0_PITCH_EXT,
            desc.stride as c_int,
            EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT,
            (desc.modifier & 0xFFFF_FFFF) as c_int,
            EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT,
            ((desc.modifier >> 32) & 0xFFFF_FFFF) as c_int,
            EGL_NONE,
        ];
        // SAFETY: Imports the live DMA-BUF FD into an `EGLImageKHR` (EGL dups the FD internally).
        let egl_image = unsafe {
            create_img(
                self.display,
                ptr::null_mut(),
                EGL_LINUX_DMA_BUF_EXT,
                ptr::null_mut(),
                attrs.as_ptr(),
            )
        };
        if egl_image.is_null() {
            return Err(DesktopError::GpuInterop(
                "eglCreateImageKHR(EGL_LINUX_DMA_BUF_EXT) failed".into(),
            ));
        }

        let (mut tex, mut fbo) = (0u32, 0u32);
        // SAFETY: Context is current; binds `egl_image` as GL_TEXTURE_2D storage and attaches FBO.
        unsafe {
            (self.gl.gen_textures)(1, &mut tex);
            (self.gl.bind_texture)(GL_TEXTURE_2D, tex);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            bind_egl_tex(GL_TEXTURE_2D, egl_image);
            (self.gl.bind_texture)(GL_TEXTURE_2D, 0);

            (self.gl.gen_framebuffers)(1, &mut fbo);
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
            (self.gl.framebuffer_texture_2d)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                tex,
                0,
            );
            let status = (self.gl.check_framebuffer_status)(GL_FRAMEBUFFER);
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            if status != GL_FRAMEBUFFER_COMPLETE || (self.gl.get_error)() != 0 {
                (self.gl.delete_framebuffers)(1, &fbo);
                (self.gl.delete_textures)(1, &tex);
                destroy_img(self.display, egl_image);
                return Err(DesktopError::GpuInterop(format!(
                    "imported DMA-BUF FBO incomplete (status={status:#x})"
                )));
            }
        }
        Ok((egl_image, tex, fbo))
    }

    /// Import a Vulkan `OPAQUE_FD` allocation into GL via `GL_EXT_memory_object_fd` and attach FBO.
    pub(crate) fn import_opaque_fd_fbo(
        &self,
        raw_fd: c_int,
        alloc_size: u64,
        width: u32,
        height: u32,
    ) -> Result<(c_uint, c_uint, c_uint)> {
        self.clear_gl_errors();
        let (
            Some(create_mem),
            Some(delete_mem),
            Some(mem_param),
            Some(import_fd),
            Some(tex_storage_mem),
        ) = (
            self.gl.create_memory_objects,
            self.gl.delete_memory_objects,
            self.gl.memory_object_parameter_iv,
            self.gl.import_memory_fd,
            self.gl.tex_storage_mem_2d,
        )
        else {
            // SAFETY: Close unused FD when extension is absent.
            unsafe { libc::close(raw_fd) };
            return Err(DesktopError::GpuInterop(
                "GL_EXT_memory_object_fd unavailable".into(),
            ));
        };

        let (mut mem_obj, mut tex, mut fbo) = (0u32, 0u32, 0u32);
        // SAFETY: `glImportMemoryFdEXT` takes ownership of `raw_fd` ONLY on success;
        // per `GL_EXT_memory_object_fd`, on GL error the caller retains ownership and closes `raw_fd`.
        unsafe {
            create_mem(1, &mut mem_obj);
            let dedicated: c_int = 1;
            mem_param(mem_obj, GL_DEDICATED_MEMORY_OBJECT_EXT, &dedicated);
            import_fd(mem_obj, alloc_size, GL_HANDLE_TYPE_OPAQUE_FD_EXT, raw_fd);
            if (self.gl.get_error)() != 0 {
                libc::close(raw_fd);
                delete_mem(1, &mem_obj);
                return Err(DesktopError::GpuInterop(
                    "glImportMemoryFdEXT failed".into(),
                ));
            }
            (self.gl.gen_textures)(1, &mut tex);
            (self.gl.bind_texture)(GL_TEXTURE_2D, tex);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_TILING_EXT, GL_OPTIMAL_TILING_EXT);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (self.gl.tex_parameter_i)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
            tex_storage_mem(
                GL_TEXTURE_2D,
                1,
                GL_RGBA8,
                width as c_int,
                height as c_int,
                mem_obj,
                0,
            );
            (self.gl.bind_texture)(GL_TEXTURE_2D, 0);
            (self.gl.gen_framebuffers)(1, &mut fbo);
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, fbo);
            (self.gl.framebuffer_texture_2d)(
                GL_FRAMEBUFFER,
                GL_COLOR_ATTACHMENT0,
                GL_TEXTURE_2D,
                tex,
                0,
            );
            let status = (self.gl.check_framebuffer_status)(GL_FRAMEBUFFER);
            (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0);
            if status != GL_FRAMEBUFFER_COMPLETE || (self.gl.get_error)() != 0 {
                (self.gl.delete_framebuffers)(1, &fbo);
                (self.gl.delete_textures)(1, &tex);
                delete_mem(1, &mem_obj);
                return Err(DesktopError::GpuInterop(format!(
                    "GL_EXT_memory_object_fd FBO incomplete (status={status:#x})"
                )));
            }
        }
        Ok((mem_obj, tex, fbo))
    }

    /// Destroy GL FBO, texture, optional EGLImage, and optional GL memory object.
    pub(crate) fn destroy_slot(
        &self,
        fbo: c_uint,
        tex: c_uint,
        egl_image: Option<EglImage>,
        mem_obj: Option<c_uint>,
    ) {
        // SAFETY: Caller has this context current; deletes owned GL/EGL objects once.
        unsafe {
            if fbo != 0 {
                (self.gl.delete_framebuffers)(1, &fbo);
            }
            if tex != 0 {
                (self.gl.delete_textures)(1, &tex);
            }
            if let (Some(img), Some(destroy)) = (egl_image, self.egl.destroy_image_khr)
                && !img.is_null()
            {
                destroy(self.display, img);
            }
            if let (Some(mem), Some(delete_mem)) = (mem_obj, self.gl.delete_memory_objects)
                && mem != 0
            {
                delete_mem(1, &mem);
            }
        }
    }
}
