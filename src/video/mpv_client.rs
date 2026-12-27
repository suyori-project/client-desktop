//! Dynamic `libmpv` ABI 2 client and event-driven render-context FFI adapter.
//!
//! All `unsafe` C-ABI calls to `libmpv` are isolated to this module.
//! Both `mpv_set_wakeup_callback` and `mpv_render_context_set_update_callback`
//! push coalesced signals into a lock-free channel for event-driven GPUI pacing.

#![allow(unsafe_code)]

use std::ffi::{CStr, c_char, c_int};
use std::path::Path;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use libloading::Library;
use suyori_contracts::suyori::plugin::v1::MediaStreamDescriptor;

use super::abi::*;
use super::mpv_loader::{MpvApi, c_string, checked, load_library};
use super::state::{MpvState, OPTIONS, PROPERTIES, parse_track_list, validate_relay_media_url};
use crate::DesktopError;

type Result<T> = std::result::Result<T, DesktopError>;

/// Coalesced wakeup signal shared with `libmpv`'s background threads.
pub(crate) struct WakeupSignal {
    pending: AtomicBool,
    tx: async_channel::Sender<()>,
}

impl WakeupSignal {
    fn new() -> (Arc<Self>, async_channel::Receiver<()>) {
        let (tx, rx) = async_channel::bounded(1);
        let signal = Arc::new(Self {
            pending: AtomicBool::new(false),
            tx,
        });
        (signal, rx)
    }

    /// Clear the coalescing flag before draining events/frames on the UI thread.
    pub(crate) fn clear(&self) {
        self.pending.store(false, Ordering::Release);
    }

    fn notify(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = self.tx.try_send(());
        }
    }
}

pub(super) extern "C" fn wakeup_trampoline(ctx: Handle) {
    if ctx.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: `ctx` is a leaked `Arc<WakeupSignal>` raw pointer that remains valid
        // until both mpv callbacks are unregistered in `MpvClient::drop`.
        let signal = unsafe { &*ctx.cast::<WakeupSignal>() };
        signal.notify();
    }));
}

/// Owned `libmpv` client handle and optional GPU render context.
pub(crate) struct MpvClient {
    _library: Library,
    pub(super) api: MpvApi,
    pub(super) client: Handle,
    pub(super) render: Handle,
    pub(super) wakeup_ptr: *const WakeupSignal,
    wakeup_rx: Option<async_channel::Receiver<()>>,
}

impl MpvClient {
    /// Create and initialize an `mpv_handle` with `vo=libmpv`, `hwdec=auto-safe`, and ASS enabled.
    pub(crate) fn new() -> Result<Self> {
        let (library, api) = load_library()?;
        // SAFETY: `mpv_create` takes no arguments and returns an owned handle or NULL.
        let client = unsafe { (api.create)() };
        if client.is_null() {
            return Err(DesktopError::Mpv("mpv_create returned null".into()));
        }
        let (signal, rx) = WakeupSignal::new();
        let wakeup_ptr = Arc::into_raw(signal);
        let instance = Self {
            _library: library,
            api,
            client,
            render: ptr::null_mut(),
            wakeup_ptr,
            wakeup_rx: Some(rx),
        };
        for &(key, value) in OPTIONS {
            let (name, option) = (c_string(key)?, c_string(value)?);
            // SAFETY: `client` is live and both CStrings remain valid during the call.
            let code =
                unsafe { (instance.api.set_option_string)(client, name.as_ptr(), option.as_ptr()) };
            if code == OPTION_NOT_FOUND
                && matches!(
                    key,
                    "load-scripts" | "ytdl" | "osc" | "audio-fallback-to-null"
                )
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
        // SAFETY: `wakeup_ptr` outlives the mpv handle; callback is cleared before drop.
        unsafe {
            (instance.api.set_wakeup_callback)(
                client,
                Some(wakeup_trampoline),
                wakeup_ptr.cast_mut().cast(),
            );
        }
        Ok(instance)
    }

    /// Take the async wakeup receiver for event-driven GPUI frame and state pacing.
    pub(crate) fn take_wakeup_receiver(&mut self) -> Option<async_channel::Receiver<()>> {
        self.wakeup_rx.take()
    }

    /// Clear the coalesced wakeup flag before draining events and checking updates.
    pub(crate) fn clear_wakeup(&self) {
        if !self.wakeup_ptr.is_null() {
            // SAFETY: `wakeup_ptr` is owned by `self` until `Drop`.
            unsafe { (&*self.wakeup_ptr).clear() };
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

    /// Queue an asynchronous `libmpv` string property update without blocking the UI thread.
    pub(crate) fn set_property(&self, name: &str, value: &str) -> Result<()> {
        self.command(&["set", name, value])
    }

    /// Configure a custom PEM CA bundle for HTTPS stream TLS verification.
    pub(crate) fn trust_ca(&self, path: &Path) -> Result<()> {
        let file = path
            .to_str()
            .ok_or_else(|| DesktopError::Mpv("invalid CA path".into()))?;
        self.command(&["set", "tls-ca-file", file])
    }

    /// Configure an optional temporary directory of external ASS fonts downloaded via `/media/`.
    pub(crate) fn set_sub_fonts_dir(&self, dir: Option<&Path>) -> Result<()> {
        let value = match dir {
            Some(path) => path
                .to_str()
                .ok_or_else(|| DesktopError::Mpv("invalid font directory path".into()))?,
            None => "",
        };
        let (name, option) = (c_string("sub-fonts-dir")?, c_string(value)?);
        // SAFETY: `client` is live and both CStrings remain valid during the call.
        let code =
            unsafe { (self.api.set_option_string)(self.client, name.as_ptr(), option.as_ptr()) };
        if code == OPTION_NOT_FOUND {
            return Ok(());
        }
        checked(code, "sub-fonts-dir")
    }

    /// Load a canonicalized local media file for playback.
    pub(crate) fn load_local(&self, path: &Path, state: &mut MpvState) -> Result<()> {
        self.poll(state)?;
        let canonical = path.canonicalize()?;
        if !canonical.is_file() {
            return Err(DesktopError::Mpv("expected a local media file".into()));
        }
        let path_str = canonical
            .to_str()
            .ok_or_else(|| DesktopError::Mpv("non-UTF-8 media path".into()))?;
        state.reset_for_load();
        self.command(&["set", "http-header-fields", ""])?;
        self.command(&["set", "aid", "auto"])?;
        self.command(&["set", "start", "none"])?;
        self.command(&["set", "pause", "no"])?;
        self.command(&["loadfile", path_str, "replace"])
    }

    /// Load a validated server-mediated `/media/` stream with zero upstream headers.
    pub(crate) fn load_stream(
        &self,
        server_origin: &str,
        stream: &MediaStreamDescriptor,
        start_seconds: Option<f64>,
        state: &mut MpvState,
    ) -> Result<()> {
        let resolved_url = validate_relay_media_url(server_origin, &stream.stream_url)?;
        self.poll(state)?;
        state.reset_for_load();
        // Server-mediated `/media/` relay uses signed opaque tickets; never forward upstream headers.
        self.command(&["set", "http-header-fields", ""])?;
        self.command(&["set", "aid", "auto"])?;
        if let Some(pos) = start_seconds.filter(|p| p.is_finite() && *p > 1.0) {
            self.command(&["set", "start", &format!("{pos:.2}")])?;
        } else {
            self.command(&["set", "start", "none"])?;
        }
        self.command(&["set", "pause", "no"])?;
        self.command(&["loadfile", &resolved_url, "replace"])
    }

    /// Read a string property from `libmpv` and release its allocation via `mpv_free`.
    fn property_string(&self, name: &str) -> Option<String> {
        let key = c_string(name).ok()?;
        // SAFETY: `client` is live; returned C string is freed immediately via `mpv_free`.
        let raw = unsafe { (self.api.get_property_string)(self.client, key.as_ptr()) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: `raw` is a non-null NUL-terminated string allocated by `libmpv`.
        let value = unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned();
        // SAFETY: `raw` was returned by `mpv_get_property_string`.
        unsafe { (self.api.free)(raw.cast()) };
        Some(value)
    }

    /// Drain all queued `libmpv` events and mirror them into `state`.
    pub(crate) fn poll(&self, state: &mut MpvState) -> Result<()> {
        self.clear_wakeup();
        loop {
            // SAFETY: Single event consumer, non-blocking (`timeout = 0.0`). Every borrowed
            // pointer inside `Event` is read and copied before the next `wait_event` call.
            let event = unsafe { (self.api.wait_event)(self.client, 0.0).as_ref() }
                .ok_or_else(|| DesktopError::Mpv("mpv_wait_event returned null".into()))?;
            checked(event.error, "playback command")?;
            match event.id {
                0 => break,
                1 | EVENT_QUEUE_OVERFLOW => {
                    return Err(DesktopError::Mpv("player event queue disconnected".into()));
                }
                EVENT_END_FILE if !event.data.is_null() => {
                    // SAFETY: `MPV_EVENT_END_FILE` delivers a valid `mpv_event_end_file`.
                    let end = unsafe { &*event.data.cast::<EndFile>() };
                    state.ended = end.reason == END_FILE_EOF;
                    state.stopped = end.reason == END_FILE_STOP;
                    if end.reason == END_FILE_ERROR || end.error < 0 {
                        state.last_error = Some(end.error);
                    }
                }
                EVENT_FILE_LOADED => {
                    state.loaded = true;
                    state.tracks_dirty = true;
                }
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
                            FORMAT_INT64 => state.int(name, *prop.data.cast::<i64>()),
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
        if state.tracks_dirty {
            state.tracks_dirty = false;
            if let Some(json) = self.property_string("track-list") {
                state.tracks = parse_track_list(&json);
            }
        }
        Ok(())
    }
}

impl Drop for MpvClient {
    fn drop(&mut self) {
        self.free_render_context();
        if !self.client.is_null() {
            // SAFETY: Unregister wakeup callback and destroy `mpv_handle` before reclaiming signal.
            unsafe {
                (self.api.set_wakeup_callback)(self.client, None, ptr::null_mut());
                (self.api.terminate_destroy)(self.client);
            }
            self.client = ptr::null_mut();
        }
        if !self.wakeup_ptr.is_null() {
            // SAFETY: Both callbacks are cleared and `mpv_handle` is destroyed; reclaim `Arc`.
            unsafe { drop(Arc::from_raw(self.wakeup_ptr)) };
            self.wakeup_ptr = ptr::null();
        }
    }
}
