//! `libmpv` GPU render-context FFI methods (`opengl` on Linux Wayland, `d3d11` on Windows).
//!
//! Separated from `mpv_client.rs` to keep each FFI module concise and single-responsibility.

#![allow(unsafe_code)]

#[cfg(target_os = "linux")]
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr;

use super::abi::*;
use super::mpv_client::{MpvClient, wakeup_trampoline};
use super::mpv_loader::checked;
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

#[cfg(target_os = "linux")]
pub(crate) type GlResolver<'a> = &'a dyn Fn(&CStr) -> *const c_void;

#[cfg(target_os = "linux")]
extern "C" fn gl_resolve_trampoline(context: Handle, name: *const c_char) -> Handle {
    if context.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `context` borrows `&GlResolver` for the duration of
        // `mpv_render_context_create`, and `name` is a NUL-terminated GL symbol.
        let (lookup, name) = unsafe { (&*context.cast::<GlResolver<'_>>(), CStr::from_ptr(name)) };
        lookup(name).cast_mut()
    }))
    .unwrap_or(ptr::null_mut())
}

impl MpvClient {
    /// Initialize an OpenGL `mpv_render_context` on the caller's current offscreen EGL context.
    #[cfg(target_os = "linux")]
    pub(crate) fn init_opengl_render(
        &mut self,
        mut resolver: GlResolver<'_>,
        wl_display: Option<Handle>,
    ) -> Result<()> {
        if !self.render.is_null() {
            return Err(DesktopError::Mpv(
                "render context already initialized".into(),
            ));
        }
        let mut init = GlInit {
            resolve: gl_resolve_trampoline,
            context: ptr::from_mut(&mut resolver).cast(),
        };
        let mut params = vec![
            Param {
                kind: PARAM_API_TYPE,
                data: c"opengl".as_ptr().cast_mut().cast(),
            },
            Param::new(PARAM_OPENGL_INIT_PARAMS, &mut init),
        ];
        if let Some(display) = wl_display
            && !display.is_null()
        {
            params.push(Param {
                kind: PARAM_WL_DISPLAY,
                data: display,
            });
        }
        params.push(Param::END);

        let mut render = ptr::null_mut();
        // SAFETY: Caller guarantees an OpenGL context is current on this thread.
        // `params` is terminated with `Param::END`, and `init`/`resolver` outlive the call.
        checked(
            unsafe {
                (self.api.render_context_create)(&mut render, self.client, params.as_mut_ptr())
            },
            "mpv_render_context_create(opengl)",
        )?;
        if render.is_null() {
            return Err(DesktopError::Mpv(
                "mpv_render_context_create(opengl) returned null".into(),
            ));
        }
        self.render = render;
        self.attach_render_update_callback();
        Ok(())
    }

    /// Initialize a Direct3D 11 `mpv_render_context` on GPUI's shared `ID3D11Device` (mpv 0.42+).
    #[cfg(target_os = "windows")]
    pub(crate) fn init_d3d11_render(&mut self, device: Handle) -> Result<()> {
        if !self.render.is_null() {
            return Err(DesktopError::Mpv(
                "render context already initialized".into(),
            ));
        }
        if device.is_null() {
            return Err(DesktopError::GpuInterop("null ID3D11Device".into()));
        }
        let mut init = D3d11Init { device };
        let mut params = [
            Param {
                kind: PARAM_API_TYPE,
                data: c"d3d11".as_ptr().cast_mut().cast(),
            },
            Param::new(PARAM_D3D11_INIT_PARAMS, &mut init),
            Param::END,
        ];
        let mut render = ptr::null_mut();
        // SAFETY: `device` is a valid `ID3D11Device*` that libmpv AddRefs per render_d3d11.h.
        // `params` is properly terminated with `Param::END` and `init` outlives the call.
        checked(
            unsafe {
                (self.api.render_context_create)(&mut render, self.client, params.as_mut_ptr())
            },
            "mpv_render_context_create(d3d11)",
        )?;
        if render.is_null() {
            return Err(DesktopError::Mpv(
                "mpv_render_context_create(d3d11) returned null".into(),
            ));
        }
        self.render = render;
        self.attach_render_update_callback();
        Ok(())
    }

    fn attach_render_update_callback(&self) {
        if !self.render.is_null() && !self.wakeup_ptr.is_null() {
            // SAFETY: `render` and `wakeup_ptr` are valid; callback is cleared in `free_render_context`.
            unsafe {
                (self.api.render_context_set_update_callback)(
                    self.render,
                    Some(wakeup_trampoline),
                    self.wakeup_ptr.cast_mut().cast(),
                );
            }
        }
    }

    /// Return `true` when `libmpv` has a newly decoded/updated frame ready to render.
    pub(crate) fn update_frame(&self) -> bool {
        if self.render.is_null() {
            return false;
        }
        // SAFETY: `render` is a live `mpv_render_context` owned by this struct.
        (unsafe { (self.api.render_context_update)(self.render) } & UPDATE_FRAME) != 0
    }

    /// Render the current video frame into an OpenGL FBO on the current EGL context.
    #[cfg(target_os = "linux")]
    pub(crate) fn render_opengl_fbo(
        &self,
        fbo_id: c_int,
        width: c_int,
        height: c_int,
        format: c_int,
        flip_y: bool,
    ) -> Result<()> {
        if self.render.is_null() {
            return Err(DesktopError::Mpv("render context not initialized".into()));
        }
        let mut fbo = GlFramebuffer {
            id: fbo_id,
            width,
            height,
            format,
        };
        let mut flip: c_int = i32::from(flip_y);
        let mut params = [
            Param::new(PARAM_OPENGL_FBO, &mut fbo),
            Param::new(PARAM_FLIP_Y, &mut flip),
            Param::END,
        ];
        // SAFETY: Caller has the matching OpenGL context current with default GL state,
        // `fbo_id` is a complete framebuffer, and `params` is terminated with `Param::END`.
        checked(
            unsafe { (self.api.render_context_render)(self.render, params.as_mut_ptr()) },
            "mpv_render_context_render(opengl)",
        )
    }

    /// Render the current video frame into a caller-owned `ID3D11Texture2D` render target.
    #[cfg(target_os = "windows")]
    pub(crate) fn render_d3d11_texture(&self, tex: Handle) -> Result<()> {
        if self.render.is_null() {
            return Err(DesktopError::Mpv("render context not initialized".into()));
        }
        if tex.is_null() {
            return Err(DesktopError::GpuInterop("null ID3D11Texture2D".into()));
        }
        let mut fbo = D3d11Fbo { tex };
        let mut params = [Param::new(PARAM_D3D11_FBO, &mut fbo), Param::END];
        // SAFETY: `tex` is a valid `ID3D11Texture2D*` created with `D3D11_BIND_RENDER_TARGET`
        // on the same `ID3D11Device` passed to `init_d3d11_render`, immediate context state
        // has been cleared per `render_d3d11.h`, and `params` is terminated with `Param::END`.
        checked(
            unsafe { (self.api.render_context_render)(self.render, params.as_mut_ptr()) },
            "mpv_render_context_render(d3d11)",
        )
    }

    /// Free the `mpv_render_context` while its graphics context is still alive and current.
    pub(crate) fn free_render_context(&mut self) {
        if !self.render.is_null() {
            let render = self.render;
            self.render = ptr::null_mut();
            // SAFETY: Unregister update callback before tearing down `mpv_render_context`.
            unsafe {
                (self.api.render_context_set_update_callback)(render, None, ptr::null_mut());
                (self.api.render_context_free)(render);
            }
        }
    }
}
