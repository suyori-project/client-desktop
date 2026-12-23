//! EGL 1.5 and OpenGL 3.3 Core C-ABI function tables and constants for Linux zero-copy interop.

#![cfg(target_os = "linux")]
#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};

use libloading::Library;

use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

pub(crate) type EglDisplay = *mut c_void;
pub(crate) type EglContext = *mut c_void;
pub(crate) type EglSurface = *mut c_void;
pub(crate) type EglConfig = *mut c_void;
pub(crate) type EglImage = *mut c_void;
pub(crate) type EglDevice = *mut c_void;
pub(crate) type EglSync = *mut c_void;

pub(crate) const GL_TEXTURE_2D: c_uint = 0x0DE1;
pub(crate) const GL_RGBA: c_uint = 0x1908;
pub(crate) const GL_RGBA8: c_uint = 0x8058;
pub(crate) const GL_UNSIGNED_BYTE: c_uint = 0x1401;
pub(crate) const GL_LINEAR: c_int = 0x2601;
pub(crate) const GL_CLAMP_TO_EDGE: c_int = 0x812F;
pub(crate) const GL_TEXTURE_MIN_FILTER: c_uint = 0x2801;
pub(crate) const GL_TEXTURE_MAG_FILTER: c_uint = 0x2800;
pub(crate) const GL_TEXTURE_WRAP_S: c_uint = 0x2802;
pub(crate) const GL_TEXTURE_WRAP_T: c_uint = 0x2803;
pub(crate) const GL_FRAMEBUFFER: c_uint = 0x8D40;
pub(crate) const GL_COLOR_ATTACHMENT0: c_uint = 0x8CE0;
pub(crate) const GL_FRAMEBUFFER_COMPLETE: c_uint = 0x8CD5;
pub(crate) const GL_BLEND: c_uint = 0x0BE2;
pub(crate) const GL_SCISSOR_TEST: c_uint = 0x0C11;
pub(crate) const GL_TEXTURE0: c_uint = 0x84C0;
pub(crate) const GL_ARRAY_BUFFER: c_uint = 0x8892;
pub(crate) const GL_UNPACK_ALIGNMENT: c_uint = 0x0CF5;
pub(crate) const GL_PACK_ALIGNMENT: c_uint = 0x0D05;
pub(crate) const GL_RENDERER: c_uint = 0x1F01;
pub(crate) const GL_DEDICATED_MEMORY_OBJECT_EXT: c_uint = 0x9581;
pub(crate) const GL_HANDLE_TYPE_OPAQUE_FD_EXT: c_uint = 0x9586;
pub(crate) const GL_TEXTURE_TILING_EXT: c_uint = 0x9580;
pub(crate) const GL_OPTIMAL_TILING_EXT: c_int = 0x9584;

pub(crate) const EGL_NONE: c_int = 0x3038;
pub(crate) const EGL_TRUE: c_uint = 1;
pub(crate) const EGL_EXTENSIONS: c_int = 0x3055;
pub(crate) const EGL_SURFACE_TYPE: c_int = 0x3033;
pub(crate) const EGL_PBUFFER_BIT: c_int = 0x0001;
pub(crate) const EGL_RENDERABLE_TYPE: c_int = 0x3040;
pub(crate) const EGL_OPENGL_BIT: c_int = 0x0008;
pub(crate) const EGL_OPENGL_API: c_uint = 0x30A2;
pub(crate) const EGL_CONTEXT_MAJOR_VERSION: c_int = 0x3098;
pub(crate) const EGL_CONTEXT_MINOR_VERSION: c_int = 0x30FB;
pub(crate) const EGL_CONTEXT_OPENGL_PROFILE_MASK: c_int = 0x30FD;
pub(crate) const EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT: c_int = 0x0001;
pub(crate) const EGL_WIDTH: c_int = 0x3057;
pub(crate) const EGL_HEIGHT: c_int = 0x3056;
pub(crate) const EGL_PLATFORM_DEVICE_EXT: c_uint = 0x313F;
pub(crate) const EGL_PLATFORM_SURFACELESS_MESA: c_uint = 0x31DD;
pub(crate) const EGL_DRM_RENDER_NODE_FILE_EXT: c_int = 0x3377;
pub(crate) const EGL_GL_TEXTURE_2D_KHR: c_uint = 0x30B1;
pub(crate) const EGL_LINUX_DMA_BUF_EXT: c_uint = 0x3270;
pub(crate) const EGL_LINUX_DRM_FOURCC_EXT: c_int = 0x3271;
pub(crate) const EGL_DMA_BUF_PLANE0_FD_EXT: c_int = 0x3272;
pub(crate) const EGL_DMA_BUF_PLANE0_OFFSET_EXT: c_int = 0x3273;
pub(crate) const EGL_DMA_BUF_PLANE0_PITCH_EXT: c_int = 0x3274;
pub(crate) const EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT: c_int = 0x3443;
pub(crate) const EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT: c_int = 0x3444;
pub(crate) const EGL_SYNC_NATIVE_FENCE_ANDROID: c_uint = 0x3144;
pub(crate) const EGL_NO_NATIVE_FENCE_FD_ANDROID: c_int = -1;

/// Function pointers dynamically resolved from `libEGL.so.1`.
pub(crate) struct EglApi {
    pub get_proc_address: unsafe extern "C" fn(*const c_char) -> *const c_void,
    pub initialize: unsafe extern "C" fn(EglDisplay, *mut c_int, *mut c_int) -> c_uint,
    pub terminate: unsafe extern "C" fn(EglDisplay) -> c_uint,
    pub query_string: unsafe extern "C" fn(EglDisplay, c_int) -> *const c_char,
    pub bind_api: unsafe extern "C" fn(c_uint) -> c_uint,
    pub choose_config:
        unsafe extern "C" fn(EglDisplay, *const c_int, *mut EglConfig, c_int, *mut c_int) -> c_uint,
    pub create_context:
        unsafe extern "C" fn(EglDisplay, EglConfig, EglContext, *const c_int) -> EglContext,
    pub destroy_context: unsafe extern "C" fn(EglDisplay, EglContext) -> c_uint,
    pub create_pbuffer_surface:
        unsafe extern "C" fn(EglDisplay, EglConfig, *const c_int) -> EglSurface,
    pub destroy_surface: unsafe extern "C" fn(EglDisplay, EglSurface) -> c_uint,
    pub make_current:
        unsafe extern "C" fn(EglDisplay, EglSurface, EglSurface, EglContext) -> c_uint,
    pub get_error: unsafe extern "C" fn() -> c_int,
    pub get_platform_display_ext:
        Option<unsafe extern "C" fn(c_uint, *mut c_void, *const c_int) -> EglDisplay>,
    pub query_devices_ext:
        Option<unsafe extern "C" fn(c_int, *mut EglDevice, *mut c_int) -> c_uint>,
    pub query_device_string_ext: Option<unsafe extern "C" fn(EglDevice, c_int) -> *const c_char>,
    pub create_image_khr: Option<
        unsafe extern "C" fn(EglDisplay, EglContext, c_uint, *mut c_void, *const c_int) -> EglImage,
    >,
    pub destroy_image_khr: Option<unsafe extern "C" fn(EglDisplay, EglImage) -> c_uint>,
    pub export_dmabuf_query: Option<
        unsafe extern "C" fn(EglDisplay, EglImage, *mut c_int, *mut c_int, *mut u64) -> c_uint,
    >,
    pub export_dmabuf: Option<
        unsafe extern "C" fn(EglDisplay, EglImage, *mut c_int, *mut c_int, *mut c_int) -> c_uint,
    >,
    pub create_sync_khr: Option<unsafe extern "C" fn(EglDisplay, c_uint, *const c_int) -> EglSync>,
    pub destroy_sync_khr: Option<unsafe extern "C" fn(EglDisplay, EglSync) -> c_uint>,
    pub dup_native_fence_fd_android: Option<unsafe extern "C" fn(EglDisplay, EglSync) -> c_int>,
}

/// Function pointers resolved via `eglGetProcAddress` (with `libGL.so.1` fallback).
pub(crate) struct GlApi {
    pub gen_textures: unsafe extern "C" fn(c_int, *mut c_uint),
    pub delete_textures: unsafe extern "C" fn(c_int, *const c_uint),
    pub bind_texture: unsafe extern "C" fn(c_uint, c_uint),
    pub tex_image_2d: unsafe extern "C" fn(
        c_uint,
        c_int,
        c_int,
        c_int,
        c_int,
        c_int,
        c_uint,
        c_uint,
        *const c_void,
    ),
    pub tex_parameter_i: unsafe extern "C" fn(c_uint, c_uint, c_int),
    pub gen_framebuffers: unsafe extern "C" fn(c_int, *mut c_uint),
    pub delete_framebuffers: unsafe extern "C" fn(c_int, *const c_uint),
    pub bind_framebuffer: unsafe extern "C" fn(c_uint, c_uint),
    pub framebuffer_texture_2d: unsafe extern "C" fn(c_uint, c_uint, c_uint, c_uint, c_int),
    pub check_framebuffer_status: unsafe extern "C" fn(c_uint) -> c_uint,
    pub flush: unsafe extern "C" fn(),
    pub finish: unsafe extern "C" fn(),
    pub get_error: unsafe extern "C" fn() -> c_uint,
    pub disable: unsafe extern "C" fn(c_uint),
    pub use_program: unsafe extern "C" fn(c_uint),
    pub active_texture: unsafe extern "C" fn(c_uint),
    pub bind_buffer: unsafe extern "C" fn(c_uint, c_uint),
    pub pixel_store_i: unsafe extern "C" fn(c_uint, c_int),
    pub get_string: unsafe extern "C" fn(c_uint) -> *const c_char,
    pub egl_image_target_texture_2d: Option<unsafe extern "C" fn(c_uint, EglImage)>,
    pub create_memory_objects: Option<unsafe extern "C" fn(c_int, *mut c_uint)>,
    pub delete_memory_objects: Option<unsafe extern "C" fn(c_int, *const c_uint)>,
    pub memory_object_parameter_iv: Option<unsafe extern "C" fn(c_uint, c_uint, *const c_int)>,
    pub import_memory_fd: Option<unsafe extern "C" fn(c_uint, u64, c_uint, c_int)>,
    pub tex_storage_mem_2d:
        Option<unsafe extern "C" fn(c_uint, c_int, c_uint, c_int, c_int, c_uint, u64)>,
}

/// Resolve core EGL 1.5 and extension symbols from `egl_lib`.
pub(crate) fn load_egl_api(egl_lib: &Library) -> Result<EglApi> {
    let missing = |err| DesktopError::GpuInterop(format!("missing EGL symbol: {err}"));
    macro_rules! egl_sym {
        ($name:literal) => {{
            // SAFETY: Signature matches EGL 1.5 headers; `egl_lib` outlives the handle.
            unsafe {
                *egl_lib
                    .get(concat!($name, "\0").as_bytes())
                    .map_err(missing)?
            }
        }};
    }
    let get_proc_address: unsafe extern "C" fn(*const c_char) -> *const c_void =
        egl_sym!("eglGetProcAddress");
    Ok(EglApi {
        get_proc_address,
        initialize: egl_sym!("eglInitialize"),
        terminate: egl_sym!("eglTerminate"),
        query_string: egl_sym!("eglQueryString"),
        bind_api: egl_sym!("eglBindAPI"),
        choose_config: egl_sym!("eglChooseConfig"),
        create_context: egl_sym!("eglCreateContext"),
        destroy_context: egl_sym!("eglDestroyContext"),
        create_pbuffer_surface: egl_sym!("eglCreatePbufferSurface"),
        destroy_surface: egl_sym!("eglDestroySurface"),
        make_current: egl_sym!("eglMakeCurrent"),
        get_error: egl_sym!("eglGetError"),
        // SAFETY: Queries standard EGL extension symbols via `eglGetProcAddress`.
        get_platform_display_ext: unsafe {
            proc_opt(get_proc_address, c"eglGetPlatformDisplayEXT")
        },
        // SAFETY: Queries standard EGL extension symbols via `eglGetProcAddress`.
        query_devices_ext: unsafe { proc_opt(get_proc_address, c"eglQueryDevicesEXT") },
        // SAFETY: Queries standard EGL extension symbols via `eglGetProcAddress`.
        query_device_string_ext: unsafe { proc_opt(get_proc_address, c"eglQueryDeviceStringEXT") },
        // SAFETY: Queries standard EGL extension symbols via `eglGetProcAddress`.
        create_image_khr: unsafe { proc_opt(get_proc_address, c"eglCreateImageKHR") },
        // SAFETY: Queries standard EGL extension symbols via `eglGetProcAddress`.
        destroy_image_khr: unsafe { proc_opt(get_proc_address, c"eglDestroyImageKHR") },
        // SAFETY: Queries standard EGL extension symbols via `eglGetProcAddress`.
        export_dmabuf_query: unsafe {
            proc_opt(get_proc_address, c"eglExportDMABUFImageQueryMESA")
        },
        // SAFETY: Queries standard EGL extension symbols via `eglGetProcAddress`.
        export_dmabuf: unsafe { proc_opt(get_proc_address, c"eglExportDMABUFImageMESA") },
        // SAFETY: Queries optional `EGL_ANDROID_native_fence_sync` extension symbols.
        create_sync_khr: unsafe { proc_opt(get_proc_address, c"eglCreateSyncKHR") },
        // SAFETY: Queries optional `EGL_KHR_fence_sync` extension symbols.
        destroy_sync_khr: unsafe { proc_opt(get_proc_address, c"eglDestroySyncKHR") },
        // SAFETY: Queries optional `EGL_ANDROID_native_fence_sync` extension symbols.
        dup_native_fence_fd_android: unsafe {
            proc_opt(get_proc_address, c"eglDupNativeFenceFDANDROID")
        },
    })
}

/// Resolve required and optional OpenGL entry points on the current context.
pub(crate) fn load_gl_api(
    get_proc: unsafe extern "C" fn(*const c_char) -> *const c_void,
    gl_lib: Option<&Library>,
) -> Result<GlApi> {
    Ok(GlApi {
        gen_textures: load_gl_symbol(get_proc, gl_lib, c"glGenTextures")?,
        delete_textures: load_gl_symbol(get_proc, gl_lib, c"glDeleteTextures")?,
        bind_texture: load_gl_symbol(get_proc, gl_lib, c"glBindTexture")?,
        tex_image_2d: load_gl_symbol(get_proc, gl_lib, c"glTexImage2D")?,
        tex_parameter_i: load_gl_symbol(get_proc, gl_lib, c"glTexParameteri")?,
        gen_framebuffers: load_gl_symbol(get_proc, gl_lib, c"glGenFramebuffers")?,
        delete_framebuffers: load_gl_symbol(get_proc, gl_lib, c"glDeleteFramebuffers")?,
        bind_framebuffer: load_gl_symbol(get_proc, gl_lib, c"glBindFramebuffer")?,
        framebuffer_texture_2d: load_gl_symbol(get_proc, gl_lib, c"glFramebufferTexture2D")?,
        check_framebuffer_status: load_gl_symbol(get_proc, gl_lib, c"glCheckFramebufferStatus")?,
        flush: load_gl_symbol(get_proc, gl_lib, c"glFlush")?,
        finish: load_gl_symbol(get_proc, gl_lib, c"glFinish")?,
        get_error: load_gl_symbol(get_proc, gl_lib, c"glGetError")?,
        disable: load_gl_symbol(get_proc, gl_lib, c"glDisable")?,
        use_program: load_gl_symbol(get_proc, gl_lib, c"glUseProgram")?,
        active_texture: load_gl_symbol(get_proc, gl_lib, c"glActiveTexture")?,
        bind_buffer: load_gl_symbol(get_proc, gl_lib, c"glBindBuffer")?,
        pixel_store_i: load_gl_symbol(get_proc, gl_lib, c"glPixelStorei")?,
        get_string: load_gl_symbol(get_proc, gl_lib, c"glGetString")?,
        // SAFETY: Queries optional GL extension entry points via `eglGetProcAddress`.
        egl_image_target_texture_2d: unsafe { proc_opt(get_proc, c"glEGLImageTargetTexture2DOES") },
        // SAFETY: Queries optional GL extension entry points via `eglGetProcAddress`.
        create_memory_objects: unsafe { proc_opt(get_proc, c"glCreateMemoryObjectsEXT") },
        // SAFETY: Queries optional GL extension entry points via `eglGetProcAddress`.
        delete_memory_objects: unsafe { proc_opt(get_proc, c"glDeleteMemoryObjectsEXT") },
        // SAFETY: Queries optional GL extension entry points via `eglGetProcAddress`.
        memory_object_parameter_iv: unsafe { proc_opt(get_proc, c"glMemoryObjectParameterivEXT") },
        // SAFETY: Queries optional GL extension entry points via `eglGetProcAddress`.
        import_memory_fd: unsafe { proc_opt(get_proc, c"glImportMemoryFdEXT") },
        // SAFETY: Queries optional GL extension entry points via `eglGetProcAddress`.
        tex_storage_mem_2d: unsafe { proc_opt(get_proc, c"glTexStorageMem2DEXT") },
    })
}

unsafe fn proc_opt<T: Copy>(
    get_proc: unsafe extern "C" fn(*const c_char) -> *const c_void,
    name: &CStr,
) -> Option<T> {
    // SAFETY: Caller supplies a valid `eglGetProcAddress` pointer and NUL-terminated symbol name.
    let ptr = unsafe { get_proc(name.as_ptr()) };
    if ptr.is_null() {
        None
    } else {
        // SAFETY: `T` is a C function pointer matching the requested EGL/GL extension symbol.
        Some(unsafe { std::mem::transmute_copy::<*const c_void, T>(&ptr) })
    }
}

fn load_gl_symbol<T: Copy>(
    get_proc: unsafe extern "C" fn(*const c_char) -> *const c_void,
    gl_lib: Option<&Library>,
    name: &CStr,
) -> Result<T> {
    // SAFETY: `get_proc` is a valid `eglGetProcAddress` entry point.
    if let Some(f) = unsafe { proc_opt::<T>(get_proc, name) } {
        return Ok(f);
    }
    if let Some(lib) = gl_lib {
        // SAFETY: Symbol matches the requested OpenGL entry point in `libGL.so.1`/`libOpenGL.so.0`.
        if let Ok(sym) = unsafe { lib.get::<T>(name.to_bytes_with_nul()) } {
            return Ok(*sym);
        }
    }
    Err(DesktopError::GpuInterop(format!(
        "missing OpenGL symbol {}",
        name.to_string_lossy()
    )))
}
