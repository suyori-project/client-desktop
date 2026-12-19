//! The libmpv client and render API layouts used by the GL adapter.
#![forbid(unsafe_code)]

use std::ffi::{c_char, c_int, c_void};

pub(crate) type Handle = *mut c_void;
pub(crate) const OPTION_NOT_FOUND: c_int = -5;

#[repr(C)]
pub(crate) struct Param {
    pub kind: c_int,
    pub data: Handle,
}

impl Param {
    pub const END: Self = Self {
        kind: 0,
        data: std::ptr::null_mut(),
    };

    pub fn new<T>(kind: c_int, data: &mut T) -> Self {
        Self {
            kind,
            data: std::ptr::from_mut(data).cast(),
        }
    }
}

#[repr(C)]
pub(crate) struct GlInit {
    pub resolve: extern "C" fn(Handle, *const c_char) -> Handle,
    pub context: Handle,
}

#[repr(C)]
pub(crate) struct Framebuffer {
    pub id: c_int,
    pub width: c_int,
    pub height: c_int,
    pub format: c_int,
}

#[repr(C)]
pub(crate) struct Event {
    pub id: c_int,
    pub error: c_int,
    pub userdata: u64,
    pub data: Handle,
}

#[repr(C)]
pub(crate) struct Property {
    pub name: *const c_char,
    pub format: c_int,
    pub data: Handle,
}

#[repr(C)]
pub(crate) struct EndFile {
    pub reason: c_int,
    pub error: c_int,
}

pub(crate) const STRING: c_int = 1;
pub(crate) const FLAG: c_int = 3;
pub(crate) const DOUBLE: c_int = 5;
pub(crate) const END_FILE: c_int = 7;
pub(crate) const FILE_LOADED: c_int = 8;
pub(crate) const SEEK: c_int = 20;
pub(crate) const PLAYBACK_RESTART: c_int = 21;
pub(crate) const PROPERTY_CHANGE: c_int = 22;
pub(crate) const QUEUE_OVERFLOW: c_int = 24;
pub(crate) const GL_API: c_int = 1;
pub(crate) const GL_INIT: c_int = 2;
pub(crate) const GL_FBO: c_int = 3;
pub(crate) const UPDATE_FRAME: u64 = 1;
