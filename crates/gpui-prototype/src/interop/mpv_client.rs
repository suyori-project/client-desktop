//! Dynamic `libmpv` ABI 2 loader and render-context FFI adapter.
//!
//! All `unsafe` C-ABI calls to `libmpv` are isolated to this module.

#![allow(unsafe_code)]

#[cfg(target_os = "linux")]
use std::ffi::c_void;
use std::ffi::{CStr, c_char, c_int};
use std::path::Path;
use std::ptr;

use libloading::Library;

use crate::PrototypeError;
use crate::interop::mpv_loader::{MpvApi, c_string, checked, load_library};
use crate::mpv::abi::*;
use crate::mpv::{MpvState, OPTIONS, PROPERTIES};

type Result<T> = std::result::Result<T, PrototypeError>;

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

/// Owned `libmpv` client handle and optional GPU render context.
pub(crate) struct MpvClient {
    _library: Library,
    api: MpvApi,
    client: Handle,
    render: Handle,
}

impl MpvClient {
    /// Create and initialize an `mpv_handle` with `vo=libmpv`, `hwdec=auto-safe`, and ASS enabled.
    pub(crate) fn new() -> Result<Self> {
        let (library, api) = load_library()?;
        // SAFETY: `mpv_create` takes no arguments and returns an owned handle or NULL.
        let client = unsafe { (api.create)() };
        if client.is_null() {
            return Err(PrototypeError::Mpv("mpv_create returned null".into()));
        }
        let instance = Self {
            _library: library,
            api,
            client,
            render: ptr::null_mut(),
        };
        for &(key, value) in OPTIONS {
            let (name, option) = (c_string(key)?, c_string(value)?);
            // SAFETY: `client` is live and both CStrings remain valid during the call.
            let code =
                unsafe { (instance.api.set_option_string)(client, name.as_ptr(), option.as_ptr()) };
            if code == OPTION_NOT_FOUND
                && value == "no"
                && matches!(key, "load-scripts" | "ytdl" | "osc")
            {
                continue;
            }
            checked(code, key)?;
        }
        // SAFETY: Single initialization of the newly created `mpv_handle`.
        checked(unsafe { (instance.api.initialize)(client) }, "initialize")?;
        for &(name, format) in PROPERTIES {
            let prop = c_string(name)?;
            // SAFETY: `libmpv` copies the property name string and queues property change events.
            checked(
                unsafe { (instance.api.observe_property)(client, 0, prop.as_ptr(), format) },
                "observe_property",
            )?;
        }
        Ok(instance)
    }

    /// Initialize an OpenGL `mpv_render_context` on the caller's current offscreen EGL context.
    #[cfg(target_os = "linux")]
    pub(crate) fn init_opengl_render(
        &mut self,
        mut resolver: GlResolver<'_>,
        wl_display: Option<Handle>,
    ) -> Result<()> {
        if !self.render.is_null() {
            return Err(PrototypeError::Mpv(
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
            return Err(PrototypeError::Mpv(
                "mpv_render_context_create(opengl) returned null".into(),
            ));
        }
        self.render = render;
        Ok(())
    }

    /// Initialize a Direct3D 11 `mpv_render_context` on GPUI's shared `ID3D11Device` (mpv 0.42+).
    #[cfg(target_os = "windows")]
    pub(crate) fn init_d3d11_render(&mut self, device: Handle) -> Result<()> {
        if !self.render.is_null() {
            return Err(PrototypeError::Mpv(
                "render context already initialized".into(),
            ));
        }
        if device.is_null() {
            return Err(PrototypeError::GpuInterop("null ID3D11Device".into()));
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
            return Err(PrototypeError::Mpv(
                "mpv_render_context_create(d3d11) returned null".into(),
            ));
        }
        self.render = render;
        Ok(())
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
            return Err(PrototypeError::Mpv("render context not initialized".into()));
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
            return Err(PrototypeError::Mpv("render context not initialized".into()));
        }
        if tex.is_null() {
            return Err(PrototypeError::GpuInterop("null ID3D11Texture2D".into()));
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
            // SAFETY: Single teardown of the owned `mpv_render_context` before destroying
            // the underlying EGL/D3D11 graphics context.
            unsafe { (self.api.render_context_free)(render) };
        }
    }

    /// Queue an asynchronous `libmpv` command without blocking the UI thread.
    pub(crate) fn command(&self, args: &[&str]) -> Result<()> {
        let owned = args
            .iter()
            .map(|s| c_string(s))
            .collect::<Result<Vec<_>>>()?;
        let mut argv: Vec<_> = owned.iter().map(|s| s.as_ptr()).collect();
        argv.push(ptr::null());
        // SAFETY: `argv` is NULL-terminated and `libmpv` copies all strings before returning.
        checked(
            unsafe { (self.api.command_async)(self.client, 0, argv.as_ptr()) },
            "mpv_command_async",
        )
    }

    /// Load a canonicalized local media file for playback.
    pub(crate) fn load_local(&self, path: &Path, state: &mut MpvState) -> Result<()> {
        self.poll(state)?;
        let canonical = path.canonicalize()?;
        if !canonical.is_file() {
            return Err(PrototypeError::Mpv("expected a local media file".into()));
        }
        let path_str = canonical
            .to_str()
            .ok_or_else(|| PrototypeError::Mpv("non-UTF-8 media path".into()))?;
        state.reset_for_load();
        self.command(&["set", "pause", "no"])?;
        self.command(&["loadfile", path_str, "replace"])
    }

    /// Drain all queued `libmpv` events and mirror them into `state`.
    pub(crate) fn poll(&self, state: &mut MpvState) -> Result<()> {
        loop {
            // SAFETY: Single event consumer, non-blocking (`timeout = 0.0`). Every borrowed
            // pointer inside `Event` is read and copied before the next `wait_event` call.
            let event = unsafe { (self.api.wait_event)(self.client, 0.0).as_ref() }
                .ok_or_else(|| PrototypeError::Mpv("mpv_wait_event returned null".into()))?;
            checked(event.error, "playback command")?;
            match event.id {
                0 => return Ok(()),
                1 | EVENT_QUEUE_OVERFLOW => {
                    return Err(PrototypeError::Mpv(
                        "player event queue disconnected".into(),
                    ));
                }
                EVENT_END_FILE if !event.data.is_null() => {
                    // SAFETY: `MPV_EVENT_END_FILE` delivers a valid `mpv_event_end_file`.
                    let end = unsafe { &*event.data.cast::<EndFile>() };
                    checked(end.error, "media playback")?;
                    state.ended = end.reason == 0;
                    state.stopped = end.reason == 2;
                }
                EVENT_FILE_LOADED => state.loaded = true,
                EVENT_SEEK => state.seeking = true,
                EVENT_PLAYBACK_RESTART => {
                    if state.seeking {
                        state.seeks += 1;
                    }
                    state.seeking = false;
                }
                EVENT_PROPERTY_CHANGE if !event.data.is_null() => {
                    // SAFETY: `MPV_EVENT_PROPERTY_CHANGE` delivers a valid `mpv_event_property`
                    // whose `data` payload type matches `prop.format`.
                    unsafe {
                        let prop = &*event.data.cast::<Property>();
                        if prop.name.is_null() || prop.data.is_null() {
                            continue;
                        }
                        let name = CStr::from_ptr(prop.name).to_bytes();
                        match prop.format {
                            FORMAT_DOUBLE => state.number(name, *prop.data.cast::<f64>()),
                            FORMAT_FLAG => state.flag(name, *prop.data.cast::<c_int>() != 0),
                            FORMAT_STRING => {
                                let ptr = *prop.data.cast::<*const c_char>();
                                if !ptr.is_null() {
                                    state.text(name, &CStr::from_ptr(ptr).to_string_lossy());
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

impl Drop for MpvClient {
    fn drop(&mut self) {
        self.free_render_context();
        if !self.client.is_null() {
            // SAFETY: Destroys the owned `mpv_handle` after any render context is freed
            // and before `_library` is unloaded.
            unsafe { (self.api.terminate_destroy)(self.client) };
            self.client = ptr::null_mut();
        }
    }
}
