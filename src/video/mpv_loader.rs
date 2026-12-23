//! Dynamic symbol loader for `libmpv` ABI 2 (`libmpv.so.2` / `libmpv-2.dll`).

#![allow(unsafe_code)]

use std::ffi::{CString, c_char, c_int, c_void};

use libloading::Library;

use super::abi::{Event, Handle, Param};
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

/// Dynamically resolved `libmpv` C-ABI function pointers.
pub(super) struct MpvApi {
    pub create: unsafe extern "C" fn() -> Handle,
    pub initialize: unsafe extern "C" fn(Handle) -> c_int,
    pub set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(Handle),
    pub command_async: unsafe extern "C" fn(Handle, u64, *const *const c_char) -> c_int,
    pub observe_property: unsafe extern "C" fn(Handle, u64, *const c_char, c_int) -> c_int,
    pub get_property_string: unsafe extern "C" fn(Handle, *const c_char) -> *mut c_char,
    pub free: unsafe extern "C" fn(*mut c_void),
    pub set_wakeup_callback: unsafe extern "C" fn(Handle, Option<extern "C" fn(Handle)>, Handle),
    pub wait_event: unsafe extern "C" fn(Handle, f64) -> *const Event,
    pub render_context_create: unsafe extern "C" fn(*mut Handle, Handle, *mut Param) -> c_int,
    pub render_context_set_update_callback:
        unsafe extern "C" fn(Handle, Option<extern "C" fn(Handle)>, Handle),
    pub render_context_update: unsafe extern "C" fn(Handle) -> u64,
    pub render_context_render: unsafe extern "C" fn(Handle, *mut Param) -> c_int,
    pub render_context_free: unsafe extern "C" fn(Handle),
}

pub(super) fn checked(code: c_int, operation: &str) -> Result<()> {
    if code < 0 {
        return Err(DesktopError::Mpv(format!("{operation} failed ({code})")));
    }
    Ok(())
}

pub(super) fn c_string(value: &str) -> Result<CString> {
    CString::new(value).map_err(|_| DesktopError::Mpv("invalid NUL in argument".into()))
}

pub(super) fn load_library() -> Result<(Library, MpvApi)> {
    #[cfg(windows)]
    let path = {
        let exe = std::env::current_exe()?;
        let preferred = exe.with_file_name("libmpv-2.dll");
        if preferred.is_file() {
            preferred
        } else {
            preferred.with_file_name("mpv-2.dll")
        }
    };
    #[cfg(not(windows))]
    let path = "libmpv.so.2";

    // SAFETY: Loads the platform's libmpv ABI 2 runtime. On Windows only the
    // DLL adjacent to the executable is loaded, never the current working directory.
    let library = unsafe { Library::new(path) }
        .map_err(|err| DesktopError::Mpv(format!("could not load libmpv 2 runtime: {err}")))?;
    let missing = |err| DesktopError::Mpv(format!("incompatible libmpv runtime: {err}"));

    macro_rules! load_api {
        ($($symbol:ident),+ $(,)?) => {
            MpvApi {
                $($symbol: {
                    // SAFETY: Function signatures match mpv/client.h and mpv/render.h.
                    // The `Library` handle is stored on `MpvClient` and dropped only
                    // after both native mpv handles have been destroyed.
                    unsafe {
                        *library
                            .get(concat!("mpv_", stringify!($symbol), "\0").as_bytes())
                            .map_err(missing)?
                    }
                }),+
            }
        };
    }

    let api = load_api!(
        create,
        initialize,
        set_option_string,
        terminate_destroy,
        command_async,
        observe_property,
        get_property_string,
        free,
        set_wakeup_callback,
        wait_event,
        render_context_create,
        render_context_set_update_callback,
        render_context_update,
        render_context_render,
        render_context_free
    );
    Ok((library, api))
}
