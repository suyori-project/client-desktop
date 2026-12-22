//! C-ABI structs and constants matching `mpv/client.h`, `mpv/render.h`,
//! `mpv/render_gl.h`, and `mpv/render_d3d11.h` (libmpv ABI 2 / mpv 0.42+).

#![forbid(unsafe_code)]

use std::ffi::{c_char, c_int, c_void};

/// Opaque native handle for `mpv_handle` or `mpv_render_context`.
pub(crate) type Handle = *mut c_void;

/// `MPV_ERROR_OPTION_NOT_FOUND` from `client.h`.
pub(crate) const OPTION_NOT_FOUND: c_int = -5;

/// `MPV_END_FILE_REASON_EOF` from `client.h`.
pub(crate) const END_FILE_EOF: c_int = 0;
/// `MPV_END_FILE_REASON_STOP` from `client.h`.
pub(crate) const END_FILE_STOP: c_int = 2;
/// `MPV_END_FILE_REASON_ERROR` from `client.h`.
pub(crate) const END_FILE_ERROR: c_int = 4;

/// `mpv_render_param` from `render.h`.
#[repr(C)]
pub(crate) struct Param {
    pub kind: c_int,
    pub data: Handle,
}

impl Param {
    /// Null-terminated sentinel ending every `mpv_render_param` array.
    pub const END: Self = Self {
        kind: 0,
        data: std::ptr::null_mut(),
    };

    /// Construct a typed render parameter borrowing `data` for the FFI call.
    pub fn new<T>(kind: c_int, data: &mut T) -> Self {
        Self {
            kind,
            data: std::ptr::from_mut(data).cast(),
        }
    }
}

/// `mpv_opengl_init_params` from `render_gl.h`.
#[repr(C)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct GlInit {
    pub resolve: extern "C" fn(Handle, *const c_char) -> Handle,
    pub context: Handle,
}

/// `mpv_opengl_fbo` from `render_gl.h`.
#[repr(C)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct GlFramebuffer {
    pub id: c_int,
    pub width: c_int,
    pub height: c_int,
    pub format: c_int,
}

/// `mpv_d3d11_init_params` from `render_d3d11.h` (mpv 0.42+).
#[repr(C)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) struct D3d11Init {
    pub device: Handle,
}

/// `mpv_d3d11_fbo` from `render_d3d11.h` (mpv 0.42+).
#[repr(C)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) struct D3d11Fbo {
    pub tex: Handle,
}

/// `mpv_event` from `client.h`.
#[repr(C)]
pub(crate) struct Event {
    pub id: c_int,
    pub error: c_int,
    pub userdata: u64,
    pub data: Handle,
}

/// `mpv_event_property` from `client.h`.
#[repr(C)]
pub(crate) struct Property {
    pub name: *const c_char,
    pub format: c_int,
    pub data: Handle,
}

/// `mpv_event_end_file` from `client.h`.
#[repr(C)]
pub(crate) struct EndFile {
    pub reason: c_int,
    pub error: c_int,
}

pub(crate) const FORMAT_STRING: c_int = 1;
pub(crate) const FORMAT_FLAG: c_int = 3;
pub(crate) const FORMAT_INT64: c_int = 4;
pub(crate) const FORMAT_DOUBLE: c_int = 5;

pub(crate) const EVENT_END_FILE: c_int = 7;
pub(crate) const EVENT_FILE_LOADED: c_int = 8;
pub(crate) const EVENT_SEEK: c_int = 20;
pub(crate) const EVENT_PLAYBACK_RESTART: c_int = 21;
pub(crate) const EVENT_PROPERTY_CHANGE: c_int = 22;
pub(crate) const EVENT_QUEUE_OVERFLOW: c_int = 24;

pub(crate) const PARAM_API_TYPE: c_int = 1;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const PARAM_OPENGL_INIT_PARAMS: c_int = 2;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const PARAM_OPENGL_FBO: c_int = 3;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const PARAM_FLIP_Y: c_int = 4;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) const PARAM_WL_DISPLAY: c_int = 9;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const PARAM_D3D11_INIT_PARAMS: c_int = 21;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) const PARAM_D3D11_FBO: c_int = 22;

pub(crate) const UPDATE_FRAME: u64 = 1;
