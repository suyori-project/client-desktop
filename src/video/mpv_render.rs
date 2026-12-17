//! Dynamic `libmpv` render-context loader and playback adapter.
//!
//! This is the **only** module in `suyori-desktop` permitted to invoke `unsafe` code, strictly
//! scoped to the C ABI boundary of `libmpv` (`libmpv.so.2` on Linux, `mpv-2.dll` on Windows).
//!
//! Every `libmpv` instance is initialized with `vo=libmpv`, `hwdec=auto-safe`, `sub-ass=yes`,
//! `embeddedfonts=yes`, and `target-colorspace-hint=yes` so frames render into GPU textures
//! composited inside the UI scene graph (ADR-0002) with zero child-window (`wid`) embedding.
//! When `libmpv` is unavailable (for example in headless CI), [`MpvRenderAdapter`] falls back
//! cleanly to an explicit simulated backend that enforces the same option and playback contract.

use std::collections::BTreeMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;

use libloading::Library;
use serde::{Deserialize, Serialize};

use crate::DesktopError;
use crate::video::compositor::{ColorspaceHint, VideoFrameTexture};

/// `libmpv` property format constant for `char*` strings (`MPV_FORMAT_STRING`).
pub const MPV_FORMAT_STRING: c_int = 1;
/// `libmpv` property format constant for boolean flags (`MPV_FORMAT_FLAG`, `c_int`).
pub const MPV_FORMAT_FLAG: c_int = 3;
/// `libmpv` property format constant for `double` values (`MPV_FORMAT_DOUBLE`).
pub const MPV_FORMAT_DOUBLE: c_int = 5;

/// `libmpv` render parameter sentinel (`MPV_RENDER_PARAM_INVALID`).
pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
/// `libmpv` render parameter selecting the graphics API (`MPV_RENDER_PARAM_API_TYPE`).
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
/// `libmpv` render parameter supplying OpenGL loader callbacks (`MPV_RENDER_PARAM_OPENGL_INIT_PARAMS`).
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
/// `libmpv` render parameter supplying target OpenGL FBO (`MPV_RENDER_PARAM_OPENGL_FBO`).
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
/// `libmpv` render parameter controlling vertical texture flip (`MPV_RENDER_PARAM_FLIP_Y`).
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;

/// Bitflag returned by `mpv_render_context_update` indicating a new frame should be rendered.
pub const MPV_RENDER_UPDATE_FRAME: u64 = 1 << 0;

/// Platform-specific shared library candidate names searched at runtime.
pub const fn candidate_library_names() -> &'static [&'static str] {
    #[cfg(target_os = "windows")]
    {
        &["mpv-2.dll", "libmpv-2.dll"]
    }
    #[cfg(not(target_os = "windows"))]
    {
        &["libmpv.so.2", "libmpv.so"]
    }
}

/// Opaque `mpv_handle` C handle.
#[repr(C)]
struct MpvHandle {
    _private: [u8; 0],
}

/// Opaque `mpv_render_context` C handle.
#[repr(C)]
struct MpvRenderContext {
    _private: [u8; 0],
}

/// C-ABI `mpv_render_param` tagged union entry.
#[repr(C)]
struct MpvRenderParam {
    param_type: c_int,
    data: *mut c_void,
}

/// Function pointer type matching `mpv_opengl_init_params::get_proc_address`.
pub type GlGetProcAddressFn =
    unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void;

/// C-ABI `mpv_opengl_init_params` structure.
#[repr(C)]
struct MpvOpenGlInitParams {
    get_proc_address: Option<GlGetProcAddressFn>,
    get_proc_address_ctx: *mut c_void,
}

/// C-ABI `mpv_opengl_fbo` structure.
#[repr(C)]
struct MpvOpenGlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

type FnMpvCreate = unsafe extern "C" fn() -> *mut MpvHandle;
type FnMpvInitialize = unsafe extern "C" fn(ctx: *mut MpvHandle) -> c_int;
type FnMpvTerminateDestroy = unsafe extern "C" fn(ctx: *mut MpvHandle);
type FnMpvFree = unsafe extern "C" fn(data: *mut c_void);
type FnMpvSetOptionString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
type FnMpvSetPropertyString =
    unsafe extern "C" fn(ctx: *mut MpvHandle, name: *const c_char, data: *const c_char) -> c_int;
type FnMpvGetProperty = unsafe extern "C" fn(
    ctx: *mut MpvHandle,
    name: *const c_char,
    format: c_int,
    data: *mut c_void,
) -> c_int;
type FnMpvCommandAsync = unsafe extern "C" fn(
    ctx: *mut MpvHandle,
    reply_userdata: u64,
    args: *const *const c_char,
) -> c_int;
type FnMpvRenderContextCreate = unsafe extern "C" fn(
    res: *mut *mut MpvRenderContext,
    mpv: *mut MpvHandle,
    params: *mut MpvRenderParam,
) -> c_int;
type FnMpvRenderContextUpdate = unsafe extern "C" fn(ctx: *mut MpvRenderContext) -> u64;
type FnMpvRenderContextRender =
    unsafe extern "C" fn(ctx: *mut MpvRenderContext, params: *mut MpvRenderParam) -> c_int;
type FnMpvRenderContextFree = unsafe extern "C" fn(ctx: *mut MpvRenderContext);

/// Raw function-pointer table resolved dynamically from `libmpv`.
struct MpvApiSymbols {
    mpv_create: FnMpvCreate,
    mpv_initialize: FnMpvInitialize,
    mpv_terminate_destroy: FnMpvTerminateDestroy,
    mpv_free: FnMpvFree,
    mpv_set_option_string: FnMpvSetOptionString,
    mpv_set_property_string: FnMpvSetPropertyString,
    mpv_get_property: FnMpvGetProperty,
    mpv_command_async: FnMpvCommandAsync,
    mpv_render_context_create: FnMpvRenderContextCreate,
    mpv_render_context_update: FnMpvRenderContextUpdate,
    mpv_render_context_render: FnMpvRenderContextRender,
    mpv_render_context_free: FnMpvRenderContextFree,
}

impl MpvApiSymbols {
    #[allow(unsafe_code)]
    fn load(library: &Library) -> Result<Self, DesktopError> {
        // SAFETY: Each symbol name and C function pointer signature matches the stable `libmpv`
        // v2 C ABI (`<mpv/client.h>` and `<mpv/render.h>`). The caller retains `Library` for at
        // least as long as these function pointers are invoked.
        unsafe {
            let load_sym = |name: &'static [u8]| -> Result<*const c_void, DesktopError> {
                library
                    .get::<*const c_void>(name)
                    .map(|sym| *sym)
                    .map_err(|err| {
                        DesktopError::Mpv(format!(
                            "missing libmpv symbol `{}`: {err}",
                            String::from_utf8_lossy(name).trim_end_matches('\0')
                        ))
                    })
            };

            Ok(Self {
                mpv_create: std::mem::transmute::<*const c_void, FnMpvCreate>(load_sym(
                    b"mpv_create\0",
                )?),
                mpv_initialize: std::mem::transmute::<*const c_void, FnMpvInitialize>(load_sym(
                    b"mpv_initialize\0",
                )?),
                mpv_terminate_destroy: std::mem::transmute::<*const c_void, FnMpvTerminateDestroy>(
                    load_sym(b"mpv_terminate_destroy\0")?,
                ),
                mpv_free: std::mem::transmute::<*const c_void, FnMpvFree>(load_sym(b"mpv_free\0")?),
                mpv_set_option_string: std::mem::transmute::<*const c_void, FnMpvSetOptionString>(
                    load_sym(b"mpv_set_option_string\0")?,
                ),
                mpv_set_property_string: std::mem::transmute::<*const c_void, FnMpvSetPropertyString>(
                    load_sym(b"mpv_set_property_string\0")?,
                ),
                mpv_get_property: std::mem::transmute::<*const c_void, FnMpvGetProperty>(load_sym(
                    b"mpv_get_property\0",
                )?),
                mpv_command_async: std::mem::transmute::<*const c_void, FnMpvCommandAsync>(
                    load_sym(b"mpv_command_async\0")?,
                ),
                mpv_render_context_create: std::mem::transmute::<
                    *const c_void,
                    FnMpvRenderContextCreate,
                >(load_sym(
                    b"mpv_render_context_create\0",
                )?),
                mpv_render_context_update: std::mem::transmute::<
                    *const c_void,
                    FnMpvRenderContextUpdate,
                >(load_sym(
                    b"mpv_render_context_update\0",
                )?),
                mpv_render_context_render: std::mem::transmute::<
                    *const c_void,
                    FnMpvRenderContextRender,
                >(load_sym(
                    b"mpv_render_context_render\0",
                )?),
                mpv_render_context_free: std::mem::transmute::<*const c_void, FnMpvRenderContextFree>(
                    load_sym(b"mpv_render_context_free\0")?,
                ),
            })
        }
    }
}

/// Declarative `libmpv` render configuration applied on adapter initialization.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvRenderConfig {
    /// Video output driver — must remain `"libmpv"` for seamless scene-graph composition.
    pub vo: String,
    /// Hardware decoding policy (`"auto-safe"` by default).
    pub hwdec: String,
    /// Enable native ASS/SSA rendering via `libass`.
    pub sub_ass: bool,
    /// Load fonts embedded inside MKV/container attachments.
    pub embedded_fonts: bool,
    /// Enable HDR colorspace hinting (`target-colorspace-hint=yes`).
    pub target_colorspace_hint: bool,
    /// Keep final frame visible at end-of-file for clean UI transitions.
    pub keep_open: bool,
    /// Disable `mpv`'s built-in on-screen controller (UI draws overlays in the scene graph).
    pub disable_builtin_osc: bool,
}

impl Default for MpvRenderConfig {
    fn default() -> Self {
        Self {
            vo: "libmpv".to_owned(),
            hwdec: "auto-safe".to_owned(),
            sub_ass: true,
            embedded_fonts: true,
            target_colorspace_hint: true,
            keep_open: true,
            disable_builtin_osc: true,
        }
    }
}

impl MpvRenderConfig {
    /// Materialize the canonical `libmpv` option pairs enforced on startup.
    pub fn to_option_pairs(&self) -> Result<Vec<(String, String)>, DesktopError> {
        if self.vo != "libmpv" {
            return Err(DesktopError::Mpv(format!(
                "vo must be `libmpv` for seamless scene-graph composition, got `{}`",
                self.vo
            )));
        }

        let yes_no = |v: bool| if v { "yes" } else { "no" }.to_owned();
        let mut opts = vec![
            ("vo".to_owned(), self.vo.clone()),
            ("hwdec".to_owned(), self.hwdec.clone()),
            ("sub-ass".to_owned(), yes_no(self.sub_ass)),
            ("embeddedfonts".to_owned(), yes_no(self.embedded_fonts)),
            (
                "target-colorspace-hint".to_owned(),
                yes_no(self.target_colorspace_hint),
            ),
            ("keep-open".to_owned(), yes_no(self.keep_open)),
        ];
        if self.disable_builtin_osc {
            opts.push(("osc".to_owned(), "no".to_owned()));
            opts.push(("osd-level".to_owned(), "0".to_owned()));
        }
        Ok(opts)
    }
}

/// Active runtime mode of [`MpvRenderAdapter`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MpvRuntimeMode {
    /// Native `libmpv` dynamic library loaded and initialized.
    NativeDynamicLibrary {
        /// Loaded shared library filename.
        library_name: String,
    },
    /// Explicit safe fallback backend used when `libmpv` is absent (e.g. headless CI).
    SimulatedFallback {
        /// Human-readable reason native loading was skipped or unavailable.
        reason: String,
    },
}

/// Result of probing dynamic `libmpv` availability on the current host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MpvProbeReport {
    /// Whether a compatible `libmpv` v2 shared library was found and all render symbols resolved.
    pub native_available: bool,
    /// Shared library candidate names probed on this platform.
    pub searched_libraries: Vec<String>,
    /// Loaded library name when `native_available` is `true`.
    pub loaded_library: Option<String>,
    /// Diagnostic message if `libmpv` was not found.
    pub diagnostic: String,
}

/// Probe whether `libmpv.so.2` (Linux) or `mpv-2.dll` (Windows) can be loaded dynamically.
#[allow(unsafe_code)]
pub fn probe_libmpv_runtime() -> MpvProbeReport {
    let candidates = candidate_library_names();
    let searched: Vec<String> = candidates.iter().map(|s| (*s).to_owned()).collect();
    let mut errors = Vec::new();

    for name in candidates {
        // SAFETY: `Library::new` loads a standard OS shared library by soname/DLL name; we only
        // inspect exported `libmpv` render symbols and immediately drop the handle.
        match unsafe { Library::new(name) } {
            Ok(lib) => match MpvApiSymbols::load(&lib) {
                Ok(_symbols) => {
                    return MpvProbeReport {
                        native_available: true,
                        searched_libraries: searched,
                        loaded_library: Some((*name).to_owned()),
                        diagnostic: format!(
                            "loaded `{name}` with all libmpv v2 render-context symbols"
                        ),
                    };
                }
                Err(err) => {
                    errors.push(format!("{name}: {err}"));
                }
            },
            Err(err) => {
                errors.push(format!("{name}: {err}"));
            }
        }
    }

    MpvProbeReport {
        native_available: false,
        searched_libraries: searched,
        loaded_library: None,
        diagnostic: format!(
            "native libmpv unavailable ({}); safe simulated fallback active",
            errors.join("; ")
        ),
    }
}

/// Dynamically loaded native `libmpv` handle and optional GPU render context.
struct NativeMpvBackend {
    library_name: String,
    symbols: MpvApiSymbols,
    handle: *mut MpvHandle,
    render_context: *mut MpvRenderContext,
    // Kept as the last field and released only after `Drop` frees `render_context` and `handle`.
    _library: Library,
}

// SAFETY: `libmpv` handles and render contexts are documented as thread-safe (`mpv_set_property`,
// `mpv_get_property`, `mpv_command_async`, and `mpv_render_context_*` synchronize internally), and
// `MpvRenderAdapter` requires `&mut self` for mutating lifecycle operations.
#[allow(unsafe_code)]
unsafe impl Send for NativeMpvBackend {}

impl NativeMpvBackend {
    #[allow(unsafe_code)]
    fn try_load(options: &[(String, String)]) -> Result<Self, DesktopError> {
        let mut last_err = String::new();
        for name in candidate_library_names() {
            // SAFETY: Loads the platform `libmpv` shared library and resolves known C ABI symbols.
            let lib = match unsafe { Library::new(name) } {
                Ok(lib) => lib,
                Err(err) => {
                    last_err = format!("{name}: {err}");
                    continue;
                }
            };

            let symbols = MpvApiSymbols::load(&lib)?;
            // SAFETY: `mpv_create` takes no arguments and returns a newly allocated `mpv_handle*`
            // or null on allocation failure.
            let handle = unsafe { (symbols.mpv_create)() };
            if handle.is_null() {
                return Err(DesktopError::Mpv("mpv_create returned null".to_owned()));
            }

            let mut backend = Self {
                library_name: (*name).to_owned(),
                symbols,
                handle,
                render_context: ptr::null_mut(),
                _library: lib,
            };

            for (key, value) in options {
                backend.set_option_string(key, value)?;
            }

            // SAFETY: `backend.handle` is a valid uninitialized `mpv_handle*` owned by `backend`.
            let rc = unsafe { (backend.symbols.mpv_initialize)(backend.handle) };
            if rc < 0 {
                return Err(DesktopError::Mpv(format!(
                    "mpv_initialize failed with status {rc}"
                )));
            }

            return Ok(backend);
        }

        Err(DesktopError::Mpv(format!(
            "unable to dynamically load libmpv ({last_err})"
        )))
    }

    #[allow(unsafe_code)]
    fn set_option_string(&mut self, name: &str, value: &str) -> Result<(), DesktopError> {
        let c_name = to_c_string(name)?;
        let c_value = to_c_string(value)?;
        // SAFETY: `self.handle` is valid and both C strings are NUL-terminated for the call.
        let rc = unsafe {
            (self.symbols.mpv_set_option_string)(self.handle, c_name.as_ptr(), c_value.as_ptr())
        };
        if rc < 0 {
            return Err(DesktopError::Mpv(format!(
                "mpv_set_option_string(`{name}`, `{value}`) failed with status {rc}"
            )));
        }
        Ok(())
    }

    #[allow(unsafe_code)]
    fn set_property_string(&mut self, name: &str, value: &str) -> Result<(), DesktopError> {
        let c_name = to_c_string(name)?;
        let c_value = to_c_string(value)?;
        // SAFETY: `self.handle` is initialized and both pointers refer to valid NUL-terminated C strings.
        let rc = unsafe {
            (self.symbols.mpv_set_property_string)(self.handle, c_name.as_ptr(), c_value.as_ptr())
        };
        if rc < 0 {
            return Err(DesktopError::Mpv(format!(
                "mpv_set_property_string(`{name}`, `{value}`) failed with status {rc}"
            )));
        }
        Ok(())
    }

    #[allow(unsafe_code)]
    fn get_property_string(&self, name: &str) -> Result<String, DesktopError> {
        let c_name = to_c_string(name)?;
        let mut raw_ptr: *mut c_char = ptr::null_mut();
        // SAFETY: `MPV_FORMAT_STRING` writes a newly allocated `char*` into `raw_ptr` which must
        // be released via `mpv_free`.
        let rc = unsafe {
            (self.symbols.mpv_get_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_STRING,
                (&raw mut raw_ptr).cast::<c_void>(),
            )
        };
        if rc < 0 {
            return Err(DesktopError::Mpv(format!(
                "mpv_get_property(`{name}`) failed with status {rc}"
            )));
        }
        if raw_ptr.is_null() {
            return Ok(String::new());
        }
        // SAFETY: `raw_ptr` is a valid NUL-terminated string allocated by `libmpv` and freed below.
        let value = unsafe { CStr::from_ptr(raw_ptr) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: `raw_ptr` was allocated by `mpv_get_property` with `MPV_FORMAT_STRING`.
        unsafe { (self.symbols.mpv_free)(raw_ptr.cast::<c_void>()) };
        Ok(value)
    }

    #[allow(unsafe_code)]
    fn get_property_double(&self, name: &str) -> Result<f64, DesktopError> {
        let c_name = to_c_string(name)?;
        let mut out: f64 = 0.0;
        // SAFETY: `MPV_FORMAT_DOUBLE` expects a valid `*mut f64` output buffer.
        let rc = unsafe {
            (self.symbols.mpv_get_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&raw mut out).cast::<c_void>(),
            )
        };
        if rc < 0 {
            return Err(DesktopError::Mpv(format!(
                "mpv_get_property(`{name}`, double) failed with status {rc}"
            )));
        }
        Ok(out)
    }

    #[allow(unsafe_code)]
    fn get_property_flag(&self, name: &str) -> Result<bool, DesktopError> {
        let c_name = to_c_string(name)?;
        let mut out: c_int = 0;
        // SAFETY: `MPV_FORMAT_FLAG` expects a valid `*mut c_int` output buffer.
        let rc = unsafe {
            (self.symbols.mpv_get_property)(
                self.handle,
                c_name.as_ptr(),
                MPV_FORMAT_FLAG,
                (&raw mut out).cast::<c_void>(),
            )
        };
        if rc < 0 {
            return Err(DesktopError::Mpv(format!(
                "mpv_get_property(`{name}`, flag) failed with status {rc}"
            )));
        }
        Ok(out != 0)
    }

    #[allow(unsafe_code)]
    fn command_async(&mut self, reply_userdata: u64, args: &[&str]) -> Result<(), DesktopError> {
        let c_strings: Vec<CString> = args
            .iter()
            .map(|arg| to_c_string(arg))
            .collect::<Result<_, _>>()?;
        let mut ptrs: Vec<*const c_char> = c_strings.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        // SAFETY: `ptrs` is a NULL-terminated array of valid NUL-terminated C strings that live
        // through the synchronous argument-copying phase of `mpv_command_async`.
        let rc =
            unsafe { (self.symbols.mpv_command_async)(self.handle, reply_userdata, ptrs.as_ptr()) };
        if rc < 0 {
            return Err(DesktopError::Mpv(format!(
                "mpv_command_async({args:?}) failed with status {rc}"
            )));
        }
        Ok(())
    }

    #[allow(unsafe_code)]
    fn attach_opengl_render_context(
        &mut self,
        get_proc_address: GlGetProcAddressFn,
        get_proc_address_ctx: *mut c_void,
    ) -> Result<(), DesktopError> {
        if !self.render_context.is_null() {
            // SAFETY: Free any previously attached render context before creating a new one.
            unsafe { (self.symbols.mpv_render_context_free)(self.render_context) };
            self.render_context = ptr::null_mut();
        }

        let api_type = to_c_string("opengl")?;
        let mut gl_init = MpvOpenGlInitParams {
            get_proc_address: Some(get_proc_address),
            get_proc_address_ctx,
        };
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr().cast_mut().cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&raw mut gl_init).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        // SAFETY: `params` is terminated by `MPV_RENDER_PARAM_INVALID` and every referenced pointer
        // (`api_type`, `gl_init`) remains alive for the duration of `mpv_render_context_create`.
        let rc = unsafe {
            (self.symbols.mpv_render_context_create)(
                &raw mut self.render_context,
                self.handle,
                params.as_mut_ptr(),
            )
        };
        if rc < 0 || self.render_context.is_null() {
            self.render_context = ptr::null_mut();
            return Err(DesktopError::Mpv(format!(
                "mpv_render_context_create failed with status {rc}"
            )));
        }
        Ok(())
    }

    #[allow(unsafe_code)]
    fn update_render_context(&mut self) -> Result<u64, DesktopError> {
        if self.render_context.is_null() {
            return Ok(0);
        }
        // SAFETY: `self.render_context` is non-null and owned by `self`.
        Ok(unsafe { (self.symbols.mpv_render_context_update)(self.render_context) })
    }

    #[allow(unsafe_code)]
    fn render_to_fbo(
        &mut self,
        fbo_id: i32,
        width: u32,
        height: u32,
        flip_y: bool,
    ) -> Result<(), DesktopError> {
        if self.render_context.is_null() {
            return Err(DesktopError::Mpv(
                "render context not attached; call attach_opengl_render_context first".to_owned(),
            ));
        }
        let width_i32 = i32::try_from(width)
            .map_err(|_| DesktopError::Mpv("render width exceeds i32::MAX".to_owned()))?;
        let height_i32 = i32::try_from(height)
            .map_err(|_| DesktopError::Mpv("render height exceeds i32::MAX".to_owned()))?;
        let mut fbo = MpvOpenGlFbo {
            fbo: fbo_id,
            w: width_i32,
            h: height_i32,
            internal_format: 0,
        };
        let mut flip_flag: c_int = if flip_y { 1 } else { 0 };
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&raw mut fbo).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_FLIP_Y,
                data: (&raw mut flip_flag).cast::<c_void>(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        // SAFETY: `self.render_context` is valid and `params` is terminated with
        // `MPV_RENDER_PARAM_INVALID` while `fbo` and `flip_flag` stay pinned on the stack.
        let rc = unsafe {
            (self.symbols.mpv_render_context_render)(self.render_context, params.as_mut_ptr())
        };
        if rc < 0 {
            return Err(DesktopError::Mpv(format!(
                "mpv_render_context_render failed with status {rc}"
            )));
        }
        Ok(())
    }
}

impl Drop for NativeMpvBackend {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: `render_context` must always be destroyed before `mpv_terminate_destroy`, and
        // both must complete before `_library` is dropped (Rust drops fields after `Drop::drop`).
        unsafe {
            if !self.render_context.is_null() {
                (self.symbols.mpv_render_context_free)(self.render_context);
                self.render_context = ptr::null_mut();
            }
            if !self.handle.is_null() {
                (self.symbols.mpv_terminate_destroy)(self.handle);
                self.handle = ptr::null_mut();
            }
        }
    }
}

/// Recorded asynchronous `libmpv` command for observability and testing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordedMpvCommand {
    /// Reply userdata identifier passed to `mpv_command_async`.
    pub reply_userdata: u64,
    /// Command argv vector (e.g. `["loadfile", "https://...", "replace"]`).
    pub args: Vec<String>,
}

/// Safe simulated backend mirroring `libmpv` state when native `libmpv` is absent.
#[derive(Debug, Clone)]
struct SimulatedMpvBackend {
    reason: String,
    properties: BTreeMap<String, String>,
    command_log: Vec<RecordedMpvCommand>,
    loaded_url: Option<String>,
    subtitle_urls: Vec<String>,
    paused: bool,
    position_seconds: f64,
    playback_rate: f64,
    frame_counter: u64,
    frame_width: u32,
    frame_height: u32,
    colorspace: ColorspaceHint,
}

impl SimulatedMpvBackend {
    fn new(reason: String, options: &[(String, String)]) -> Self {
        let mut properties = BTreeMap::new();
        for (k, v) in options {
            properties.insert(k.clone(), v.clone());
        }
        properties.insert("pause".to_owned(), "no".to_owned());
        properties.insert("speed".to_owned(), "1.000".to_owned());
        properties.insert("time-pos".to_owned(), "0.000".to_owned());

        Self {
            reason,
            properties,
            command_log: Vec::new(),
            loaded_url: None,
            subtitle_urls: Vec::new(),
            paused: false,
            position_seconds: 0.0,
            playback_rate: 1.0,
            frame_counter: 0,
            frame_width: 1920,
            frame_height: 1080,
            colorspace: ColorspaceHint::Hdr10Pq,
        }
    }

    fn set_property(&mut self, name: &str, value: &str) -> Result<(), DesktopError> {
        self.properties.insert(name.to_owned(), value.to_owned());
        match name {
            "pause" => {
                self.paused = matches!(value, "yes" | "true" | "1");
            }
            "speed" => {
                let parsed: f64 = value.parse().map_err(|_| {
                    DesktopError::Mpv(format!("invalid numeric speed value `{value}`"))
                })?;
                if !parsed.is_finite() || parsed <= 0.0 {
                    return Err(DesktopError::Mpv(format!(
                        "speed must be finite and positive, got `{value}`"
                    )));
                }
                self.playback_rate = parsed;
            }
            "time-pos" => {
                let parsed: f64 = value.parse().map_err(|_| {
                    DesktopError::Mpv(format!("invalid numeric time-pos value `{value}`"))
                })?;
                if !parsed.is_finite() || parsed < 0.0 {
                    return Err(DesktopError::Mpv(format!(
                        "time-pos must be finite and non-negative, got `{value}`"
                    )));
                }
                self.position_seconds = parsed;
            }
            _ => {}
        }
        Ok(())
    }

    fn run_command(&mut self, reply_userdata: u64, args: &[&str]) -> Result<(), DesktopError> {
        self.command_log.push(RecordedMpvCommand {
            reply_userdata,
            args: args.iter().map(|a| (*a).to_owned()).collect(),
        });

        match args.first().copied() {
            Some("loadfile") => {
                let url = args
                    .get(1)
                    .ok_or_else(|| DesktopError::Mpv("loadfile requires a URL".to_owned()))?;
                self.loaded_url = Some((*url).to_owned());
                self.position_seconds = 0.0;
                self.paused = false;
                self.properties.insert("pause".to_owned(), "no".to_owned());
                self.properties
                    .insert("time-pos".to_owned(), "0.000".to_owned());
            }
            Some("seek") => {
                let target_str = args
                    .get(1)
                    .ok_or_else(|| DesktopError::Mpv("seek requires target seconds".to_owned()))?;
                let target: f64 = target_str.parse().map_err(|_| {
                    DesktopError::Mpv(format!("invalid seek target `{target_str}`"))
                })?;
                let mode = args.get(2).copied().unwrap_or("relative");
                if mode.starts_with("absolute") {
                    self.position_seconds = target.max(0.0);
                } else {
                    self.position_seconds = (self.position_seconds + target).max(0.0);
                }
                self.properties.insert(
                    "time-pos".to_owned(),
                    format!("{:.3}", self.position_seconds),
                );
            }
            Some("sub-add") => {
                if let Some(sub_url) = args.get(1) {
                    self.subtitle_urls.push((*sub_url).to_owned());
                }
            }
            Some("stop") => {
                self.loaded_url = None;
                self.paused = true;
                self.properties.insert("pause".to_owned(), "yes".to_owned());
            }
            _ => {}
        }
        Ok(())
    }
}

enum MpvBackendKind {
    Native(Box<NativeMpvBackend>),
    Simulated(SimulatedMpvBackend),
}

/// High-level `libmpv` render-context adapter shared by the desktop playback controller.
pub struct MpvRenderAdapter {
    config: MpvRenderConfig,
    configured_options: BTreeMap<String, String>,
    command_seq: u64,
    frame_seq: u64,
    backend: MpvBackendKind,
    // Shadow state kept in sync for deterministic inspection regardless of backend.
    last_known_url: Option<String>,
    last_known_position: f64,
    last_known_rate: f64,
    last_known_paused: bool,
    last_known_colorspace: ColorspaceHint,
    render_width: u32,
    render_height: u32,
}

impl MpvRenderAdapter {
    /// Attempt to load native `libmpv` dynamically, falling back cleanly to the simulated engine
    /// when the host has no `libmpv` shared library installed.
    pub fn try_load_or_fallback(config: MpvRenderConfig) -> Result<Self, DesktopError> {
        let option_pairs = config.to_option_pairs()?;
        let configured_options: BTreeMap<String, String> = option_pairs.iter().cloned().collect();

        let backend = match NativeMpvBackend::try_load(&option_pairs) {
            Ok(native) => MpvBackendKind::Native(Box::new(native)),
            Err(err) => {
                MpvBackendKind::Simulated(SimulatedMpvBackend::new(err.to_string(), &option_pairs))
            }
        };

        Ok(Self {
            config,
            configured_options,
            command_seq: 0,
            frame_seq: 0,
            backend,
            last_known_url: None,
            last_known_position: 0.0,
            last_known_rate: 1.0,
            last_known_paused: false,
            last_known_colorspace: ColorspaceHint::Hdr10Pq,
            render_width: 1920,
            render_height: 1080,
        })
    }

    /// Explicitly construct the safe simulated adapter (ideal for deterministic tests and headless CI).
    pub fn simulated(config: MpvRenderConfig) -> Result<Self, DesktopError> {
        let option_pairs = config.to_option_pairs()?;
        let configured_options: BTreeMap<String, String> = option_pairs.iter().cloned().collect();
        let backend = MpvBackendKind::Simulated(SimulatedMpvBackend::new(
            "explicit simulated mode".to_owned(),
            &option_pairs,
        ));

        Ok(Self {
            config,
            configured_options,
            command_seq: 0,
            frame_seq: 0,
            backend,
            last_known_url: None,
            last_known_position: 0.0,
            last_known_rate: 1.0,
            last_known_paused: false,
            last_known_colorspace: ColorspaceHint::Hdr10Pq,
            render_width: 1920,
            render_height: 1080,
        })
    }

    /// Return the active [`MpvRuntimeMode`].
    pub fn runtime_mode(&self) -> MpvRuntimeMode {
        match &self.backend {
            MpvBackendKind::Native(native) => MpvRuntimeMode::NativeDynamicLibrary {
                library_name: native.library_name.clone(),
            },
            MpvBackendKind::Simulated(sim) => MpvRuntimeMode::SimulatedFallback {
                reason: sim.reason.clone(),
            },
        }
    }

    /// Return the validated [`MpvRenderConfig`].
    pub fn config(&self) -> &MpvRenderConfig {
        &self.config
    }

    /// Inspect all startup options and subsequently updated string properties.
    pub fn configured_options(&self) -> &BTreeMap<String, String> {
        &self.configured_options
    }

    /// Attach a host OpenGL `get_proc_address` callback to initialize the native `mpv_render_context`.
    ///
    /// On the simulated backend this is a validated no-op.
    pub fn attach_opengl_render_context(
        &mut self,
        get_proc_address: GlGetProcAddressFn,
        get_proc_address_ctx: *mut c_void,
    ) -> Result<(), DesktopError> {
        match &mut self.backend {
            MpvBackendKind::Native(native) => {
                native.attach_opengl_render_context(get_proc_address, get_proc_address_ctx)
            }
            MpvBackendKind::Simulated(_) => Ok(()),
        }
    }

    /// Set a `libmpv` string property while rejecting forbidden child-window embedding (`wid`).
    pub fn set_property_string(&mut self, name: &str, value: &str) -> Result<(), DesktopError> {
        if name.eq_ignore_ascii_case("wid") {
            return Err(DesktopError::Mpv(
                "setting `wid` is forbidden: ADR-0002 requires seamless `vo=libmpv` composition"
                    .to_owned(),
            ));
        }
        if name.eq_ignore_ascii_case("vo") && value != "libmpv" {
            return Err(DesktopError::Mpv(format!(
                "changing `vo` away from `libmpv` (`{value}`) violates seamless composition"
            )));
        }

        match &mut self.backend {
            MpvBackendKind::Native(native) => native.set_property_string(name, value)?,
            MpvBackendKind::Simulated(sim) => sim.set_property(name, value)?,
        }
        self.configured_options
            .insert(name.to_owned(), value.to_owned());

        match name {
            "pause" => self.last_known_paused = matches!(value, "yes" | "true" | "1"),
            "speed" => {
                if let Ok(rate) = value.parse::<f64>() {
                    self.last_known_rate = rate;
                }
            }
            "time-pos" => {
                if let Ok(pos) = value.parse::<f64>() {
                    self.last_known_position = pos;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Read a string property from `libmpv`.
    pub fn get_property_string(&self, name: &str) -> Result<String, DesktopError> {
        match &self.backend {
            MpvBackendKind::Native(native) => native.get_property_string(name),
            MpvBackendKind::Simulated(sim) => sim.properties.get(name).cloned().ok_or_else(|| {
                DesktopError::Mpv(format!("property `{name}` not set on simulated backend"))
            }),
        }
    }

    /// Read a floating-point property from `libmpv` (e.g. `time-pos`, `speed`).
    pub fn get_property_double(&self, name: &str) -> Result<f64, DesktopError> {
        match &self.backend {
            MpvBackendKind::Native(native) => native.get_property_double(name),
            MpvBackendKind::Simulated(sim) => match name {
                "time-pos" => Ok(sim.position_seconds),
                "speed" => Ok(sim.playback_rate),
                _ => sim
                    .properties
                    .get(name)
                    .and_then(|v| v.parse::<f64>().ok())
                    .ok_or_else(|| {
                        DesktopError::Mpv(format!("double property `{name}` unavailable"))
                    }),
            },
        }
    }

    /// Read a boolean flag property from `libmpv` (e.g. `pause`, `sub-ass`, `embeddedfonts`).
    pub fn get_property_flag(&self, name: &str) -> Result<bool, DesktopError> {
        match &self.backend {
            MpvBackendKind::Native(native) => native.get_property_flag(name),
            MpvBackendKind::Simulated(sim) => match name {
                "pause" => Ok(sim.paused),
                _ => sim
                    .properties
                    .get(name)
                    .map(|v| matches!(v.as_str(), "yes" | "true" | "1"))
                    .ok_or_else(|| {
                        DesktopError::Mpv(format!("flag property `{name}` unavailable"))
                    }),
            },
        }
    }

    /// Dispatch an asynchronous `libmpv` command (`mpv_command_async`) and return its request ID.
    pub fn command_async(&mut self, args: &[&str]) -> Result<u64, DesktopError> {
        if args.is_empty() {
            return Err(DesktopError::Mpv(
                "command_async requires arguments".to_owned(),
            ));
        }
        self.command_seq = self.command_seq.saturating_add(1);
        let reply_id = self.command_seq;

        match &mut self.backend {
            MpvBackendKind::Native(native) => native.command_async(reply_id, args)?,
            MpvBackendKind::Simulated(sim) => sim.run_command(reply_id, args)?,
        }
        Ok(reply_id)
    }

    /// Load a media stream URL with optional required HTTP headers and start playback.
    pub fn load_stream(
        &mut self,
        stream_url: &str,
        required_headers: &BTreeMap<String, String>,
        width: u32,
        height: u32,
        colorspace: ColorspaceHint,
    ) -> Result<(), DesktopError> {
        if stream_url.trim().is_empty() {
            return Err(DesktopError::Mpv("stream URL must not be empty".to_owned()));
        }
        if !required_headers.is_empty() {
            let formatted = required_headers
                .iter()
                .map(|(k, v)| format!("{k}: {v}"))
                .collect::<Vec<_>>()
                .join(",");
            self.set_property_string("http-header-fields", &formatted)?;
        }

        self.command_async(&["loadfile", stream_url, "replace"])?;
        self.last_known_url = Some(stream_url.to_owned());
        self.last_known_position = 0.0;
        self.last_known_paused = false;
        self.last_known_colorspace = colorspace;
        if width > 0 && height > 0 {
            self.render_width = width;
            self.render_height = height;
            if let MpvBackendKind::Simulated(sim) = &mut self.backend {
                sim.frame_width = width;
                sim.frame_height = height;
                sim.colorspace = colorspace;
            }
        }
        Ok(())
    }

    /// Attach an external subtitle track (ASS/SSA/VTT/SRT) via `sub-add`.
    pub fn add_subtitle_track(&mut self, track_uri: &str) -> Result<(), DesktopError> {
        if track_uri.trim().is_empty() {
            return Err(DesktopError::Mpv(
                "subtitle track URI must not be empty".to_owned(),
            ));
        }
        self.command_async(&["sub-add", track_uri, "select"])?;
        Ok(())
    }

    /// Seek to an exact absolute playback timestamp in seconds.
    pub fn seek_absolute(&mut self, target_seconds: f64) -> Result<(), DesktopError> {
        if !target_seconds.is_finite() || target_seconds < 0.0 {
            return Err(DesktopError::Mpv(
                "seek target must be finite and non-negative".to_owned(),
            ));
        }
        let formatted = format!("{target_seconds:.3}");
        self.command_async(&["seek", &formatted, "absolute+exact"])?;
        self.last_known_position = target_seconds;
        Ok(())
    }

    /// Set playback pause state.
    pub fn set_paused(&mut self, paused: bool) -> Result<(), DesktopError> {
        self.set_property_string("pause", if paused { "yes" } else { "no" })
    }

    /// Set playback speed multiplier (used for Watch Together soft rate nudging).
    pub fn set_playback_rate(&mut self, rate: f64) -> Result<(), DesktopError> {
        if !rate.is_finite() || rate <= 0.0 {
            return Err(DesktopError::Mpv(
                "playback rate must be finite and positive".to_owned(),
            ));
        }
        let formatted = format!("{rate:.4}");
        self.set_property_string("speed", &formatted)
    }

    /// Advance simulated playback position by `delta_seconds` (for deterministic playback tests).
    pub fn advance_simulated_clock(&mut self, delta_seconds: f64) -> Result<(), DesktopError> {
        if !delta_seconds.is_finite() || delta_seconds < 0.0 {
            return Err(DesktopError::Mpv(
                "delta_seconds must be finite and non-negative".to_owned(),
            ));
        }
        if let MpvBackendKind::Simulated(sim) = &mut self.backend
            && !sim.paused
        {
            sim.position_seconds += delta_seconds * sim.playback_rate;
            sim.properties.insert(
                "time-pos".to_owned(),
                format!("{:.3}", sim.position_seconds),
            );
            self.last_known_position = sim.position_seconds;
        }
        Ok(())
    }

    /// Return current playback position in seconds.
    pub fn position_seconds(&self) -> f64 {
        self.get_property_double("time-pos")
            .unwrap_or(self.last_known_position)
    }

    /// Return current playback rate multiplier.
    pub fn playback_rate(&self) -> f64 {
        self.get_property_double("speed")
            .unwrap_or(self.last_known_rate)
    }

    /// Return whether playback is currently paused.
    pub fn is_paused(&self) -> bool {
        self.get_property_flag("pause")
            .unwrap_or(self.last_known_paused)
    }

    /// Return whether playback is actively playing (not paused).
    pub fn is_playing(&self) -> bool {
        !self.is_paused()
    }

    /// Return the currently loaded stream URL, if any.
    pub fn loaded_stream_url(&self) -> Option<&str> {
        self.last_known_url.as_deref()
    }

    /// Return recorded commands when running on the simulated backend.
    pub fn recorded_commands(&self) -> &[RecordedMpvCommand] {
        match &self.backend {
            MpvBackendKind::Native(_) => &[],
            MpvBackendKind::Simulated(sim) => &sim.command_log,
        }
    }

    /// Poll `mpv_render_context_update` and render the next GPU texture frame into `fbo_id`.
    pub fn render_next_frame(
        &mut self,
        fbo_id: i32,
        width: u32,
        height: u32,
        flip_y: bool,
    ) -> Result<VideoFrameTexture, DesktopError> {
        let target_w = if width > 0 { width } else { self.render_width };
        let target_h = if height > 0 {
            height
        } else {
            self.render_height
        };

        match &mut self.backend {
            MpvBackendKind::Native(native) => {
                let flags = native.update_render_context()?;
                if flags & MPV_RENDER_UPDATE_FRAME != 0 {
                    native.render_to_fbo(fbo_id, target_w, target_h, flip_y)?;
                }
            }
            MpvBackendKind::Simulated(sim) => {
                sim.frame_counter = sim.frame_counter.saturating_add(1);
            }
        }

        self.frame_seq = self.frame_seq.saturating_add(1);
        let handle = u64::try_from(fbo_id.max(1)).unwrap_or(1);
        Ok(VideoFrameTexture {
            frame_id: self.frame_seq,
            texture_handle: handle,
            width: target_w,
            height: target_h,
            pts_seconds: self.position_seconds(),
            colorspace: self.last_known_colorspace,
            flip_y,
        })
    }
}

fn to_c_string(input: &str) -> Result<CString, DesktopError> {
    CString::new(input)
        .map_err(|_| DesktopError::Mpv(format!("string contains interior NUL byte: `{input}`")))
}
