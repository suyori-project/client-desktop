//! Offscreen EGL + OpenGL 3.3 Core context management for zero-copy
//! `libmpv` rendering on Linux Wayland.

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use std::ffi::{CStr, c_int, c_void};
use std::os::fd::{FromRawFd, OwnedFd};
use std::ptr;

use libloading::Library;

use super::linux_egl_api::*;
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

/// Owned offscreen EGL + OpenGL context paired with GPUI's Vulkan GPU.
pub(crate) struct EglContextHandle {
    _egl_lib: Library,
    gl_lib: Option<Library>,
    pub(super) egl: EglApi,
    pub(super) gl: GlApi,
    pub(super) display: EglDisplay,
    surface: EglSurface,
    pub(super) context: EglContext,
    renderer_name: String,
    has_native_fence_sync: bool,
}

impl EglContextHandle {
    /// Open an offscreen EGL + OpenGL 3.3 Core context matching GPUI's Vulkan physical GPU.
    pub(crate) fn open(want_software: bool, render_node: Option<&str>) -> Result<Self> {
        // SAFETY: Loads the system EGL 1.5 dispatcher (`libEGL.so.1`).
        let egl_lib = unsafe { Library::new("libEGL.so.1") }
            .map_err(|e| DesktopError::GpuInterop(format!("could not load libEGL.so.1: {e}")))?;
        // SAFETY: Optional fallback for core GL 1.x symbols not returned by `eglGetProcAddress`.
        let gl_lib = unsafe {
            Library::new("libOpenGL.so.0")
                .or_else(|_| Library::new("libGL.so.1"))
                .ok()
        };

        let egl = load_egl_api(&egl_lib)?;
        let display = select_display(&egl, want_software, render_node)?;
        // SAFETY: `display` is initialized; bind desktop OpenGL API for `libmpv`.
        if unsafe { (egl.bind_api)(EGL_OPENGL_API) } != EGL_TRUE {
            // SAFETY: Cleanup initialized display on failure.
            unsafe { (egl.terminate)(display) };
            return Err(DesktopError::GpuInterop(
                "eglBindAPI(EGL_OPENGL_API) failed".into(),
            ));
        }

        let cfg_attrs = [
            EGL_SURFACE_TYPE,
            EGL_PBUFFER_BIT,
            EGL_RENDERABLE_TYPE,
            EGL_OPENGL_BIT,
            EGL_NONE,
        ];
        let mut config: EglConfig = ptr::null_mut();
        let mut num_configs: c_int = 0;
        // SAFETY: `display` is live and `cfg_attrs` is EGL_NONE-terminated.
        unsafe {
            (egl.choose_config)(
                display,
                cfg_attrs.as_ptr(),
                &mut config,
                1,
                &mut num_configs,
            )
        };
        let chosen_cfg = if num_configs > 0 {
            config
        } else {
            ptr::null_mut()
        };

        let ctx_core = [
            EGL_CONTEXT_MAJOR_VERSION,
            3,
            EGL_CONTEXT_MINOR_VERSION,
            3,
            EGL_CONTEXT_OPENGL_PROFILE_MASK,
            EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT,
            EGL_NONE,
        ];
        let ctx_fallback = [EGL_NONE];
        // SAFETY: Creates an OpenGL context on `display` (preferring 3.3 Core).
        let context = unsafe {
            let ctx = (egl.create_context)(display, chosen_cfg, ptr::null_mut(), ctx_core.as_ptr());
            if ctx.is_null() {
                (egl.create_context)(display, chosen_cfg, ptr::null_mut(), ctx_fallback.as_ptr())
            } else {
                ctx
            }
        };
        if context.is_null() {
            // SAFETY: Cleanup initialized display on failure.
            unsafe { (egl.terminate)(display) };
            return Err(DesktopError::GpuInterop(
                "eglCreateContext failed for OpenGL".into(),
            ));
        }

        let surface = bind_offscreen_surface(&egl, display, chosen_cfg, context)?;
        let gl = load_gl_api(egl.get_proc_address, gl_lib.as_ref())?;

        // SAFETY: OpenGL context is current; `glGetString(GL_RENDERER)` returns a static C string.
        let renderer_name = unsafe {
            let ptr = (gl.get_string)(GL_RENDERER);
            if ptr.is_null() {
                "unknown".to_owned()
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        };

        // SAFETY: Queries static EGL extension string on the live `display`.
        let has_native_fence_sync = unsafe {
            let ptr = (egl.query_string)(display, EGL_EXTENSIONS);
            !ptr.is_null()
                && CStr::from_ptr(ptr)
                    .to_str()
                    .is_ok_and(|exts| exts.contains("EGL_ANDROID_native_fence_sync"))
        } && egl.create_sync_khr.is_some()
            && egl.destroy_sync_khr.is_some()
            && egl.dup_native_fence_fd_android.is_some();

        Ok(Self {
            _egl_lib: egl_lib,
            gl_lib,
            egl,
            gl,
            display,
            surface,
            context,
            renderer_name,
            has_native_fence_sync,
        })
    }

    /// Return the OpenGL `GL_RENDERER` string of this offscreen context.
    pub(crate) fn renderer_name(&self) -> &str {
        &self.renderer_name
    }

    /// Resolve a GL symbol pointer for `libmpv`'s `mpv_opengl_init_params`.
    pub(crate) fn gl_proc_address(&self, name: &CStr) -> *const c_void {
        // SAFETY: `get_proc_address` is valid for the lifetime of `_egl_lib`.
        let ptr = unsafe { (self.egl.get_proc_address)(name.as_ptr()) };
        if !ptr.is_null() {
            return ptr;
        }
        if let Some(lib) = &self.gl_lib {
            // SAFETY: Fallback symbol lookup in `libOpenGL.so.0` / `libGL.so.1`.
            if let Ok(sym) = unsafe { lib.get::<*const c_void>(name.to_bytes_with_nul()) } {
                return *sym;
            }
        }
        ptr::null()
    }

    /// Make this offscreen OpenGL context current on the calling thread.
    pub(crate) fn make_current(&self) -> Result<()> {
        // SAFETY: `display`, `surface`, and `context` are owned and live until `Drop`.
        if unsafe {
            (self.egl.make_current)(self.display, self.surface, self.surface, self.context)
        } != EGL_TRUE
        {
            return Err(DesktopError::GpuInterop("eglMakeCurrent failed".into()));
        }
        Ok(())
    }

    /// Reset OpenGL state to defaults expected by `mpv/render_gl.h`.
    pub(crate) fn prepare_mpv_state(&self) {
        // SAFETY: Caller has made this OpenGL context current on the calling thread.
        unsafe {
            (self.gl.disable)(GL_BLEND);
            (self.gl.disable)(GL_SCISSOR_TEST);
            (self.gl.use_program)(0);
            (self.gl.active_texture)(GL_TEXTURE0);
            (self.gl.bind_texture)(GL_TEXTURE_2D, 0);
            (self.gl.bind_buffer)(GL_ARRAY_BUFFER, 0);
            (self.gl.pixel_store_i)(GL_UNPACK_ALIGNMENT, 4);
            (self.gl.pixel_store_i)(GL_PACK_ALIGNMENT, 4);
        }
    }

    /// Unbind FBO and export an explicit `sync_file` acquire fence via
    /// `EGL_ANDROID_native_fence_sync` when supported, falling back to `glFinish()`.
    pub(crate) fn finish_frame(&self, want_native_fence: bool) -> Option<OwnedFd> {
        // SAFETY: Context is current; unbinds FBO before creating fence or finishing.
        unsafe { (self.gl.bind_framebuffer)(GL_FRAMEBUFFER, 0) };
        if want_native_fence
            && self.has_native_fence_sync
            && let (Some(create_sync), Some(destroy_sync), Some(dup_fd)) = (
                self.egl.create_sync_khr,
                self.egl.destroy_sync_khr,
                self.egl.dup_native_fence_fd_android,
            )
        {
            let attrs = [EGL_NONE];
            // SAFETY: Context is current and `EGL_ANDROID_native_fence_sync` is advertised.
            let sync =
                unsafe { create_sync(self.display, EGL_SYNC_NATIVE_FENCE_ANDROID, attrs.as_ptr()) };
            if !sync.is_null() {
                // SAFETY: Flush GL command stream before duplicating the native fence FD.
                unsafe { (self.gl.flush)() };
                // SAFETY: Duplicates the sync file FD; caller takes ownership if `>= 0`.
                let fd = unsafe { dup_fd(self.display, sync) };
                // SAFETY: Always destroy the temporary `EGLSyncKHR` handle.
                unsafe { destroy_sync(self.display, sync) };
                if fd >= 0 && fd != EGL_NO_NATIVE_FENCE_FD_ANDROID {
                    // SAFETY: `fd` is a valid newly duplicated `sync_file` descriptor.
                    return Some(unsafe { OwnedFd::from_raw_fd(fd) });
                }
            }
        }
        // SAFETY: Explicit fence unavailable or not requested; ensure GL writes complete.
        unsafe { (self.gl.finish)() };
        None
    }

    pub(super) fn clear_gl_errors(&self) {
        // SAFETY: Context is current; drains stale GL error flags before probing a new interop path.
        unsafe { while (self.gl.get_error)() != 0 {} }
    }
}

impl Drop for EglContextHandle {
    fn drop(&mut self) {
        // SAFETY: Unbinds and destroys the owned EGL context, optional pbuffer, and display
        // before `_egl_lib` is unloaded.
        unsafe {
            (self.egl.make_current)(
                self.display,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            );
            if !self.surface.is_null() {
                (self.egl.destroy_surface)(self.display, self.surface);
            }
            if !self.context.is_null() {
                (self.egl.destroy_context)(self.display, self.context);
            }
            if !self.display.is_null() {
                (self.egl.terminate)(self.display);
            }
        }
    }
}

fn bind_offscreen_surface(
    egl: &EglApi,
    display: EglDisplay,
    config: EglConfig,
    context: EglContext,
) -> Result<EglSurface> {
    // SAFETY: Tries surfaceless makeCurrent (`EGL_KHR_surfaceless_context`) first.
    if unsafe { (egl.make_current)(display, ptr::null_mut(), ptr::null_mut(), context) } == EGL_TRUE
    {
        return Ok(ptr::null_mut());
    }
    let pbuf_attrs = [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE];
    // SAFETY: Creates a minimal 1x1 offscreen pbuffer when surfaceless makeCurrent fails.
    let pbuf = unsafe { (egl.create_pbuffer_surface)(display, config, pbuf_attrs.as_ptr()) };
    if pbuf.is_null() || unsafe { (egl.make_current)(display, pbuf, pbuf, context) } != EGL_TRUE {
        // SAFETY: Clean up partial EGL objects on failure.
        unsafe {
            if !pbuf.is_null() {
                (egl.destroy_surface)(display, pbuf);
            }
            (egl.destroy_context)(display, context);
            (egl.terminate)(display);
        }
        return Err(DesktopError::GpuInterop(
            "eglMakeCurrent failed for offscreen OpenGL context".into(),
        ));
    }
    Ok(pbuf)
}

fn select_display(
    egl: &EglApi,
    want_software: bool,
    render_node: Option<&str>,
) -> Result<EglDisplay> {
    let get_plat = egl.get_platform_display_ext.ok_or_else(|| {
        DesktopError::GpuInterop("eglGetPlatformDisplayEXT is unavailable".into())
    })?;

    if let (Some(query_devs), Some(query_str)) =
        (egl.query_devices_ext, egl.query_device_string_ext)
    {
        let mut devices = [ptr::null_mut(); 16];
        let mut count: c_int = 0;
        // SAFETY: Enumerates up to 16 `EGLDeviceEXT` handles into `devices`.
        if unsafe { query_devs(devices.len() as c_int, devices.as_mut_ptr(), &mut count) }
            == EGL_TRUE
        {
            let count = (count as usize).min(devices.len());
            for &device in &devices[..count] {
                // SAFETY: `device` is a valid `EGLDeviceEXT` from `eglQueryDevicesEXT`.
                let ext_ptr = unsafe { query_str(device, EGL_EXTENSIONS) };
                let exts = if ext_ptr.is_null() {
                    ""
                } else {
                    // SAFETY: EGL returns a NUL-terminated static extension string.
                    unsafe { CStr::from_ptr(ext_ptr) }.to_str().unwrap_or("")
                };
                let is_sw = exts.contains("EGL_MESA_device_software");
                let node_matches = if let Some(target_node) = render_node {
                    if exts.contains("EGL_EXT_device_drm_render_node") {
                        // SAFETY: Extension advertised; queries render-node file path.
                        let node_ptr = unsafe { query_str(device, EGL_DRM_RENDER_NODE_FILE_EXT) };
                        !node_ptr.is_null()
                            // SAFETY: EGL returns a NUL-terminated device path string.
                            && unsafe { CStr::from_ptr(node_ptr) }.to_str().ok() == Some(target_node)
                    } else {
                        false
                    }
                } else {
                    false
                };

                if (want_software && is_sw) || (!want_software && node_matches) {
                    // SAFETY: Creates an `EGLDisplay` for the matched `EGLDeviceEXT`.
                    let dpy = unsafe { get_plat(EGL_PLATFORM_DEVICE_EXT, device, ptr::null()) };
                    if !dpy.is_null() {
                        let (mut maj, mut min) = (0, 0);
                        // SAFETY: Initializes candidate display; skips mismatched vendor ICDs.
                        if unsafe { (egl.initialize)(dpy, &mut maj, &mut min) } == EGL_TRUE {
                            return Ok(dpy);
                        }
                    }
                }
            }
        }
    }

    // SAFETY: Fallback to surfaceless Mesa display when no explicit device match succeeded.
    let dpy = unsafe { get_plat(EGL_PLATFORM_SURFACELESS_MESA, ptr::null_mut(), ptr::null()) };
    if !dpy.is_null() {
        let (mut maj, mut min) = (0, 0);
        // SAFETY: Initializes the surfaceless display.
        if unsafe { (egl.initialize)(dpy, &mut maj, &mut min) } == EGL_TRUE {
            return Ok(dpy);
        }
    }

    Err(DesktopError::GpuInterop(
        "could not initialize an offscreen EGL display matching GPUI's Vulkan GPU".into(),
    ))
}
