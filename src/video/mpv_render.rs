//! The only foreign-function boundary. Both the GL context and the libmpv
//! render context stay on eframe's window thread for their entire lifetime.
#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;
use std::sync::Arc;

use eframe::glow::{self, HasContext};
use libloading::Library;

use crate::DesktopError;
use crate::video::abi::*;
use crate::video::player::{OPTIONS, PROPERTIES, State};

struct Api {
    create: unsafe extern "C" fn() -> Handle,
    initialize: unsafe extern "C" fn(Handle) -> c_int,
    set_option_string: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    terminate_destroy: unsafe extern "C" fn(Handle),
    command_async: unsafe extern "C" fn(Handle, u64, *const *const c_char) -> c_int,
    observe_property: unsafe extern "C" fn(Handle, u64, *const c_char, c_int) -> c_int,
    wait_event: unsafe extern "C" fn(Handle, f64) -> *const Event,
    render_context_create: unsafe extern "C" fn(*mut Handle, Handle, *mut Param) -> c_int,
    render_context_update: unsafe extern "C" fn(Handle) -> u64,
    render_context_render: unsafe extern "C" fn(Handle, *mut Param) -> c_int,
    render_context_free: unsafe extern "C" fn(Handle),
}

type Result<T> = std::result::Result<T, DesktopError>;
type Resolver<'a> = &'a dyn Fn(&CStr) -> *const c_void;

fn checked(code: c_int, operation: &str) -> Result<()> {
    if code < 0 {
        return Err(DesktopError::Mpv(format!("{operation} failed ({code})")));
    }
    Ok(())
}

fn string(value: &str) -> Result<CString> {
    CString::new(value).map_err(|_| DesktopError::Mpv("invalid command argument".into()))
}

fn load() -> Result<(Library, Api)> {
    #[cfg(windows)]
    let path = {
        let file = std::env::current_exe()?.with_file_name("libmpv-2.dll");
        if file.is_file() {
            file
        } else {
            file.with_file_name("mpv-2.dll")
        }
    };
    #[cfg(not(windows))]
    let path = "libmpv.so.2";

    // SAFETY: load the platform's trusted libmpv ABI 2 runtime. On Windows
    // resolve the adjacent DLL only, never the process working directory.
    let library = unsafe { Library::new(path) }
        .map_err(|_| DesktopError::Mpv("install the libmpv 2 runtime".into()))?;
    let missing = |_| DesktopError::Mpv("incompatible libmpv runtime".into());
    macro_rules! load_api {
        ($($symbol:ident),+ $(,)?) => {
            Api { $($symbol: {
                // SAFETY: Api mirrors client.h and render.h. The library is
                // retained until after both native handles are destroyed.
                unsafe { *library.get(concat!("mpv_", stringify!($symbol), "\0").as_bytes())
                    .map_err(missing)? }
            }),+ }
        }
    }
    let api = load_api!(
        create,
        initialize,
        set_option_string,
        terminate_destroy,
        command_async,
        observe_property,
        wait_event,
        render_context_create,
        render_context_update,
        render_context_render,
        render_context_free
    );
    Ok((library, api))
}

extern "C" fn resolve(context: Handle, name: *const c_char) -> Handle {
    if context.is_null() || name.is_null() {
        return ptr::null_mut();
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: render.h borrows the initialization parameters for the
        // duration of render_context_create. mpv supplies a C symbol name.
        let (lookup, name) = unsafe { (&*context.cast::<Resolver<'_>>(), CStr::from_ptr(name)) };
        lookup(name).cast_mut()
    }))
    .unwrap_or(ptr::null_mut())
}

pub(crate) struct Renderer {
    _library: Library,
    api: Api,
    client: Handle,
    render: Handle,
    gl: Arc<glow::Context>,
    target: Option<Target>,
}

struct Target {
    texture: glow::Texture,
    framebuffer: glow::Framebuffer,
    size: [i32; 2],
    id: eframe::egui::TextureId,
}

// render_gl.h requires default GL state at entry. egui_glow leaves its
// premultiplied-alpha blend enabled, along with the UI shader, buffers and
// texture. A video conversion pass can otherwise blend into stale contents.
fn prepare_video(gl: &glow::Context) {
    // SAFETY: called only while eframe's GL context is current on the
    // window thread. The UI painter rebinds its own state for each frame.
    unsafe {
        gl.disable(glow::BLEND);
        gl.disable(glow::SCISSOR_TEST);
        gl.use_program(None);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
    }
}

impl Renderer {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self> {
        let gl = cc
            .gl
            .clone()
            .ok_or_else(|| DesktopError::Compositor("OpenGL unavailable".into()))?;
        let mut lookup = cc
            .get_proc_address
            .ok_or_else(|| DesktopError::Compositor("missing OpenGL loader".into()))?;
        let (library, api) = load()?;
        // SAFETY: create takes no arguments. A non-null result is owned here.
        let client = unsafe { (api.create)() };
        if client.is_null() {
            return Err(DesktopError::Mpv("could not create player".into()));
        }
        let mut engine = Self {
            _library: library,
            api,
            client,
            render: ptr::null_mut(),
            gl,
            target: None,
        };
        for &(key, value) in OPTIONS {
            let (name, option) = (string(key)?, string(value)?);
            // SAFETY: the handle is live and both input strings outlive the call.
            let code =
                unsafe { (engine.api.set_option_string)(client, name.as_ptr(), option.as_ptr()) };
            // Script-free builds have no scripting switches. Only accept an
            // absent option when we explicitly requested disabling that feature.
            if code == OPTION_NOT_FOUND
                && value == "no"
                && matches!(key, "load-scripts" | "ytdl" | "osc")
            {
                continue;
            }
            checked(code, key)?;
        }
        // SAFETY: this is the sole initialization of the newly created handle.
        checked(unsafe { (engine.api.initialize)(client) }, "initialize")?;
        for &(name, format) in PROPERTIES {
            let name = string(name)?;
            // SAFETY: mpv copies the property name and queues typed updates.
            checked(
                unsafe { (engine.api.observe_property)(client, 0, name.as_ptr(), format) },
                "observe property",
            )?;
        }
        let mut init = GlInit {
            resolve,
            context: ptr::from_mut(&mut lookup).cast(),
        };
        let mut params = [
            Param {
                kind: GL_API,
                data: c"opengl".as_ptr().cast_mut().cast(),
            },
            Param::new(GL_INIT, &mut init),
            Param::END,
        ];
        prepare_video(&engine.gl);
        let mut render = ptr::null_mut();
        // SAFETY: eframe has the GL context current here. render.h specifies
        // a terminated parameter array and borrows init and lookup until return.
        checked(
            unsafe { (engine.api.render_context_create)(&mut render, client, params.as_mut_ptr()) },
            "create OpenGL context",
        )?;
        if render.is_null() {
            return Err(DesktopError::Mpv("missing OpenGL render context".into()));
        }
        engine.render = render;
        Ok(engine)
    }

    pub fn command(&self, args: &[&str]) -> Result<()> {
        let strings = args.iter().map(|s| string(s)).collect::<Result<Vec<_>>>()?;
        let mut argv: Vec<_> = strings.iter().map(|s| s.as_ptr()).collect();
        argv.push(ptr::null());
        // SAFETY: mpv copies the terminated argv array and strings before
        // returning. Use the async API to avoid blocking the render thread.
        checked(
            unsafe { (self.api.command_async)(self.client, 0, argv.as_ptr()) },
            "command",
        )
    }

    pub fn poll(&self, state: &mut State) -> Result<()> {
        loop {
            // SAFETY: one event consumer, nonblocking. All borrowed payloads
            // are read and copied before the next wait_event call.
            let event = unsafe { (self.api.wait_event)(self.client, 0.0).as_ref() }
                .ok_or_else(|| DesktopError::Mpv("missing player event".into()))?;
            checked(event.error, "playback command")?;
            match event.id {
                0 => return Ok(()),
                1 | QUEUE_OVERFLOW => return Err(DesktopError::Mpv("player disconnected".into())),
                END_FILE if !event.data.is_null() => {
                    // SAFETY: MPV_EVENT_END_FILE carries an mpv_event_end_file.
                    let end = unsafe { &*event.data.cast::<EndFile>() };
                    checked(end.error, "media playback")?;
                    state.ended = end.reason == 0;
                    state.stopped = end.reason == 2;
                }
                FILE_LOADED => state.loaded = true,
                SEEK => state.seeking = true,
                PLAYBACK_RESTART => {
                    if state.seeking {
                        state.seeks += 1;
                    }
                    state.seeking = false;
                }
                PROPERTY_CHANGE if !event.data.is_null() => {
                    // SAFETY: mpv_event_property specifies its payload type by
                    // format. NONE and absent data represent unavailable values.
                    unsafe {
                        let prop = &*event.data.cast::<Property>();
                        if prop.name.is_null() || prop.data.is_null() {
                            continue;
                        }
                        let name = CStr::from_ptr(prop.name).to_bytes();
                        match prop.format {
                            DOUBLE => state.number(name, *prop.data.cast::<f64>()),
                            FLAG => state.flag(name, *prop.data.cast::<c_int>() != 0),
                            STRING => {
                                let value = *prop.data.cast::<*const c_char>();
                                if !value.is_null() {
                                    state.text(name, &CStr::from_ptr(value).to_string_lossy());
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

    pub fn draw(
        &mut self,
        frame: &mut eframe::Frame,
        size: [i32; 2],
    ) -> Result<(eframe::egui::TextureId, bool)> {
        let gl = &self.gl;
        prepare_video(gl);
        if self.target.is_none() {
            // SAFETY: called only during eframe update on the current GL
            // context. eframe takes texture ownership, we retain the FBO.
            unsafe {
                let framebuffer = gl.create_framebuffer().map_err(DesktopError::Compositor)?;
                let texture = gl.create_texture().map_err(|e| {
                    gl.delete_framebuffer(framebuffer);
                    DesktopError::Compositor(e)
                })?;
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                for p in [glow::TEXTURE_MIN_FILTER, glow::TEXTURE_MAG_FILTER] {
                    gl.tex_parameter_i32(glow::TEXTURE_2D, p, glow::LINEAR as i32);
                }
                self.target = Some(Target {
                    texture,
                    framebuffer,
                    size: [0, 0],
                    id: frame.register_native_glow_texture(texture),
                });
            }
        }
        let target = self
            .target
            .as_mut()
            .ok_or_else(|| DesktopError::Compositor("missing target".into()))?;
        let [width, height] = size;
        let resized = target.size != size;
        if resized {
            // SAFETY: allocate storage on our still-registered texture. Both
            // objects belong to this GL context. Restore the window target.
            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(target.texture));
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    width,
                    height,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(target.texture),
                    0,
                );
                let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                if status != glow::FRAMEBUFFER_COMPLETE || gl.get_error() != glow::NO_ERROR {
                    return Err(DesktopError::Compositor(
                        "could not allocate video framebuffer".into(),
                    ));
                }
            }
            target.size = size;
        }
        // SAFETY: nonblocking update on this thread's attached render context.
        let changed = unsafe { (self.api.render_context_update)(self.render) } & UPDATE_FRAME != 0;
        if changed || resized {
            let mut fbo = Framebuffer {
                id: target.framebuffer.0.get() as i32,
                width,
                height,
                format: glow::RGBA8 as i32,
            };
            // The first GL texture row maps to egui's top edge. No Y flip.
            let mut params = [Param::new(GL_FBO, &mut fbo), Param::END];
            // SAFETY: params and the complete FBO are live for the whole call.
            let result =
                unsafe { (self.api.render_context_render)(self.render, params.as_mut_ptr()) };
            // SAFETY: return to eframe's current window framebuffer.
            unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
            checked(result, "render frame")?;
        }
        Ok((target.id, changed))
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: eframe releases the application in on_exit with its GL
        // context still current. Drop partial creations in the same order.
        unsafe {
            if !self.render.is_null() {
                prepare_video(&self.gl);
                (self.api.render_context_free)(self.render);
            }
            if let Some(target) = &self.target {
                self.gl.delete_framebuffer(target.framebuffer);
            }
            (self.api.terminate_destroy)(self.client);
        }
    }
}
