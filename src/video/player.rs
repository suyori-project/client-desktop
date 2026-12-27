//! Safe cross-platform zero-copy video surface controller over `libmpv`
//! with event-driven wakeup pacing and automatic GPU device-loss recovery.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::GpuCanvasContext;
use suyori_client_core::playback::PlaybackContinuation;
use suyori_contracts::suyori::plugin::v1::MediaStreamDescriptor;
use tempfile::TempDir;

#[cfg(target_os = "linux")]
use super::abi::Handle;
#[cfg(target_os = "linux")]
use super::linux_bridge::{LinuxBridge, LinuxFrame};
use super::mpv_client::MpvClient;
#[cfg(target_os = "linux")]
use super::probe_renderer::ProbeRendererMetrics;
use super::state::{MpvState, format_mpv_alang, validate_relay_media_url};
#[cfg(target_os = "windows")]
use super::windows_d3d11::WindowsBridge;
use crate::DesktopError;

/// Media input queued for playback once GPUI's GPU device is attached.
#[derive(Clone)]
pub(crate) enum VideoSource {
    /// Canonical local media file (used by `--probe-compositor` and local verification).
    Local(PathBuf),
    /// Server-mediated `/media/` relay stream with optional resume/failover continuation.
    Stream {
        server_origin: String,
        stream: Box<MediaStreamDescriptor>,
        start_seconds: Option<f64>,
        external_subtitles: Vec<String>,
        font_dir: Option<Arc<TempDir>>,
        continuation: Option<PlaybackContinuation>,
        alang: Option<String>,
    },
}

/// Zero-copy `libmpv` playback controller composited inside a GPUI `gpu_canvas`.
pub(crate) struct VideoPlayer {
    mpv: MpvClient,
    pub(crate) state: MpvState,
    pending_source: Option<VideoSource>,
    pending_external_subtitles: Vec<String>,
    pending_continuation: Option<PlaybackContinuation>,
    font_dir: Option<Arc<TempDir>>,
    #[cfg(target_os = "linux")]
    wl_display: Option<Handle>,
    #[cfg(target_os = "linux")]
    probe_metrics: Option<ProbeRendererMetrics>,
    #[cfg(target_os = "linux")]
    bridge: Option<LinuxBridge>,
    #[cfg(target_os = "windows")]
    bridge: Option<WindowsBridge>,
    target_size: [u32; 2],
    resize_count: u64,
}

impl VideoPlayer {
    /// Initialize `libmpv` (without creating any child windows) and optionally queue a source.
    pub(crate) fn new(source: Option<VideoSource>) -> Result<Self, DesktopError> {
        let mpv = MpvClient::new()?;
        Ok(Self {
            mpv,
            state: MpvState::default(),
            pending_source: source,
            pending_external_subtitles: Vec::new(),
            pending_continuation: None,
            font_dir: None,
            #[cfg(target_os = "linux")]
            wl_display: None,
            #[cfg(target_os = "linux")]
            probe_metrics: None,
            bridge: None,
            target_size: [0, 0],
            resize_count: 0,
        })
    }

    /// Take the event-driven wakeup channel driven by `libmpv` wakeup and render-update callbacks.
    pub(crate) fn take_wakeup_receiver(&mut self) -> Option<async_channel::Receiver<()>> {
        self.mpv.take_wakeup_receiver()
    }

    /// Configure a custom PEM CA bundle for HTTPS playback streams.
    pub(crate) fn trust_ca(&self, path: &Path) -> Result<(), DesktopError> {
        self.mpv.trust_ca(path)
    }

    /// Attach probe-mode Wayland metrics (`wl_display*` + capture-device bridge for `OPAQUE_FD`).
    #[cfg(target_os = "linux")]
    pub(crate) fn set_probe_metrics(&mut self, metrics: ProbeRendererMetrics) {
        self.wl_display = metrics.wl_display();
        self.probe_metrics = Some(metrics);
    }

    /// Queue or immediately start playing `source`.
    pub(crate) fn load(&mut self, source: VideoSource) -> Result<(), DesktopError> {
        self.state.ended = false;
        if self.bridge.is_some() {
            self.load_now(source)
        } else {
            self.pending_source = Some(source);
            Ok(())
        }
    }

    /// Poll `libmpv` events into [`Self::state`], attach queued external `/media/` subtitles
    /// once loaded, and restore failover track selections.
    pub(crate) fn poll(&mut self) -> Result<(), DesktopError> {
        self.mpv.poll(&mut self.state)?;
        if self.state.loaded && !self.pending_external_subtitles.is_empty() {
            let subs = std::mem::take(&mut self.pending_external_subtitles);
            for url in subs {
                self.mpv.command(&["sub-add", &url, "auto"])?;
            }
        }
        if self.state.loaded
            && !self.state.tracks.is_empty()
            && let Some(cont) = self.pending_continuation.take()
        {
            if let Some(lang) = cont.audio_language.as_deref()
                && let Some(aid) = self.state.find_matching_audio_track(lang)
            {
                let _ = self.select_audio_track(Some(aid));
            }
            if (cont.subtitle_language.is_some() || cont.subtitle_track_id.is_some())
                && let Some(sid) = self.state.find_matching_subtitle_track(
                    cont.subtitle_language.as_deref(),
                    cont.subtitle_track_id.as_deref(),
                )
            {
                let _ = self.select_subtitle_track(Some(sid));
            }
        }
        Ok(())
    }

    /// Toggle pause state.
    pub(crate) fn toggle_pause(&self) -> Result<(), DesktopError> {
        self.mpv.command(&["cycle", "pause"])
    }

    /// Toggle styled ASS subtitle visibility.
    pub(crate) fn toggle_subtitles(&self) -> Result<(), DesktopError> {
        self.mpv.command(&["cycle", "sub-visibility"])
    }

    /// Select an audio track by `libmpv` track ID (`None` disables audio).
    pub(crate) fn select_audio_track(&self, id: Option<i64>) -> Result<(), DesktopError> {
        let value = id.map_or_else(|| "no".to_owned(), |v| v.to_string());
        self.mpv.command(&["set", "aid", &value])
    }

    /// Select a subtitle track by `libmpv` track ID (`None` hides subtitles).
    pub(crate) fn select_subtitle_track(&self, id: Option<i64>) -> Result<(), DesktopError> {
        match id {
            Some(track_id) => {
                self.mpv.command(&["set", "sid", &track_id.to_string()])?;
                self.mpv.command(&["set", "sub-visibility", "yes"])
            }
            None => self.mpv.command(&["set", "sub-visibility", "no"]),
        }
    }

    /// Adjust subtitle delay in seconds.
    pub(crate) fn set_subtitle_delay(&self, delay_seconds: f64) -> Result<(), DesktopError> {
        if !delay_seconds.is_finite() {
            return Err(DesktopError::Mpv("invalid subtitle delay".into()));
        }
        self.mpv
            .command(&["set", "sub-delay", &format!("{delay_seconds:.2}")])
    }

    /// Toggle original ASS/SSA styling (`true` = preserve ASS styling, `false` = strip).
    pub(crate) fn set_preserve_ass_styling(&self, preserve: bool) -> Result<(), DesktopError> {
        self.mpv.command(&[
            "set",
            "sub-ass-override",
            if preserve { "no" } else { "force" },
        ])
    }

    /// Toggle `libmpv`'s GPU debanding filter.
    pub(crate) fn toggle_deband(&self) -> Result<(), DesktopError> {
        self.mpv.command(&["cycle", "deband"])
    }

    /// Set playback speed (`0.5` to `2.0`).
    pub(crate) fn set_speed(&self, rate: f64) -> Result<(), DesktopError> {
        if !rate.is_finite() || !(0.25..=4.0).contains(&rate) {
            return Err(DesktopError::Mpv("invalid playback rate".into()));
        }
        self.mpv.command(&["set", "speed", &format!("{rate:.2}")])
    }

    /// Set output volume (`0` to `100`).
    pub(crate) fn set_volume(&self, level: f64) -> Result<(), DesktopError> {
        if !level.is_finite() {
            return Err(DesktopError::Mpv("invalid volume".into()));
        }
        let clamped = level.clamp(0.0, 100.0);
        self.mpv
            .command(&["set", "volume", &format!("{clamped:.0}")])
    }

    /// Explicitly set audio mute state (`true` = muted, `false` = unmuted).
    pub(crate) fn set_muted(&self, muted: bool) -> Result<(), DesktopError> {
        self.mpv
            .command(&["set", "mute", if muted { "yes" } else { "no" }])
    }

    /// Seek to an exact absolute timestamp in seconds.
    pub(crate) fn seek_exact(&self, seconds: f64) -> Result<(), DesktopError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(DesktopError::Mpv("invalid seek timestamp".into()));
        }
        self.mpv
            .command(&["seek", &seconds.to_string(), "absolute+exact"])
    }

    /// Seek relative to the current position in seconds.
    pub(crate) fn seek_relative(&self, delta: f64) -> Result<(), DesktopError> {
        if !delta.is_finite() {
            return Err(DesktopError::Mpv("invalid seek delta".into()));
        }
        self.mpv.command(&["seek", &delta.to_string(), "relative"])
    }

    /// Stop active playback cleanly and clear any custom HTTP headers or font directories.
    pub(crate) fn stop(&mut self) -> Result<(), DesktopError> {
        self.state.ended = false;
        self.pending_external_subtitles.clear();
        self.pending_continuation = None;
        self.font_dir = None;
        let _ = self.mpv.set_sub_fonts_dir(None);
        self.mpv.command(&["stop"])?;
        self.mpv.set_property("alang", "")?;
        self.mpv.set_property("aid", "auto")?;
        self.mpv.command(&["set", "http-header-fields", ""])
    }

    /// Current GPU video render target dimensions in physical pixels.
    pub(crate) fn target_size(&self) -> [u32; 2] {
        self.target_size
    }

    /// Number of times the GPU video target was reallocated after initial creation.
    pub(crate) fn resize_count(&self) -> u64 {
        self.resize_count
    }

    /// Zero-copy GPU transport identifier once initialized.
    pub(crate) fn transport(&self) -> &'static str {
        self.bridge
            .as_ref()
            .map_or("uninitialized", |b| b.transport())
    }

    /// GPU adapter description reported by the platform bridge.
    pub(crate) fn adapter_name(&self) -> String {
        self.bridge
            .as_ref()
            .map_or_else(|| "uninitialized".to_owned(), |b| b.adapter_name())
    }

    /// Paint the latest GPU-resident video frame into GPUI's `gpu_canvas` with zero CPU readback.
    /// Automatically recovers if GPUI recreated its GPU device after a device-loss event.
    pub(crate) fn paint(&mut self, gpu: &mut GpuCanvasContext<'_, '_>) -> Result<(), DesktopError> {
        self.mpv.poll(&mut self.state)?;
        self.ensure_bridge(gpu)?;

        if let Some(source) = self.pending_source.take() {
            self.load_now(source)?;
        }

        let bounds = gpu.bounds();
        let scale = gpu.scale_factor();
        let width = (f32::from(bounds.size.width) * scale).round().max(1.0) as u32;
        let height = (f32::from(bounds.size.height) * scale).round().max(1.0) as u32;
        if self.target_size != [0, 0] && self.target_size != [width, height] {
            self.resize_count += 1;
        }
        self.target_size = [width, height];

        let changed = self.draw_platform(gpu, width, height)?;
        if changed && self.state.loaded && self.state.has_video {
            self.state.frames += 1;
        }
        Ok(())
    }

    /// Release the `libmpv` render context before GPUI tears down its GPU device.
    pub(crate) fn shutdown(&mut self) {
        self.pending_external_subtitles.clear();
        self.pending_continuation = None;
        self.font_dir = None;
        if let Some(mut bridge) = self.bridge.take() {
            bridge.shutdown(&mut self.mpv);
        } else {
            self.mpv.free_render_context();
        }
    }

    fn load_now(&mut self, source: VideoSource) -> Result<(), DesktopError> {
        match source {
            VideoSource::Local(path) => {
                self.pending_external_subtitles.clear();
                self.pending_continuation = None;
                self.font_dir = None;
                let _ = self.mpv.set_sub_fonts_dir(None);
                self.mpv.set_property("alang", "")?;
                self.mpv.load_local(&path, &mut self.state)
            }
            VideoSource::Stream {
                server_origin,
                stream,
                start_seconds,
                external_subtitles,
                font_dir,
                continuation,
                alang,
            } => {
                let effective_start = start_seconds.or_else(|| {
                    continuation
                        .as_ref()
                        .map(|c| c.position_seconds)
                        .filter(|p| *p > 1.0)
                });
                let validated_subs = external_subtitles
                    .into_iter()
                    .map(|url| validate_relay_media_url(&server_origin, &url))
                    .collect::<Result<Vec<_>, _>>()?;
                let effective_alang =
                    effective_stream_alang(continuation.as_ref(), alang.as_deref());
                self.mpv
                    .set_sub_fonts_dir(font_dir.as_deref().map(TempDir::path))?;
                self.mpv.set_property("alang", &effective_alang)?;
                self.mpv
                    .load_stream(&server_origin, &stream, effective_start, &mut self.state)?;
                self.font_dir = font_dir;
                self.pending_external_subtitles = validated_subs;
                self.pending_continuation = continuation;
                Ok(())
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn ensure_bridge(&mut self, gpu: &mut GpuCanvasContext<'_, '_>) -> Result<(), DesktopError> {
        let (device, _queue) = gpu
            .try_device::<super::probe_renderer::ProbeWaylandRenderer>()
            .or_else(|| gpu.try_device::<gpui_wgpu::WgpuRenderer>())
            .or_else(|| gpu.try_device::<gpui_wgpu::WgpuHeadlessRenderer>())
            .ok_or_else(|| {
                DesktopError::GpuInterop(
                    "GPUI Linux window did not lend a Vulkan wgpu device".into(),
                )
            })?;
        if self
            .bridge
            .as_ref()
            .is_some_and(|bridge| bridge.matches_device(&device))
        {
            return Ok(());
        }
        if let Some(mut stale) = self.bridge.take() {
            stale.shutdown(&mut self.mpv);
        }
        self.bridge = Some(LinuxBridge::new(
            device,
            &mut self.mpv,
            self.wl_display,
            self.probe_metrics.clone(),
        )?);
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn draw_platform(
        &mut self,
        gpu: &mut GpuCanvasContext<'_, '_>,
        width: u32,
        height: u32,
    ) -> Result<bool, DesktopError> {
        let bridge = self
            .bridge
            .as_mut()
            .ok_or_else(|| DesktopError::GpuInterop("Linux GPU bridge not initialized".into()))?;
        let (frame, changed) = bridge.draw(&self.mpv, width, height)?;
        if self.state.loaded && self.state.has_video {
            match frame {
                LinuxFrame::DmaBuf(handle) => gpu.paint_surface(handle),
                LinuxFrame::ImportedTexture(handle) => {
                    gpu.paint_texture(handle, gpui::Corners::default(), 1.0, false);
                }
            }
        }
        Ok(changed)
    }

    #[cfg(target_os = "windows")]
    fn ensure_bridge(&mut self, gpu: &mut GpuCanvasContext<'_, '_>) -> Result<(), DesktopError> {
        let device = gpu
            .try_device::<gpui_windows::DirectXRenderer>()
            .ok_or_else(|| {
                DesktopError::GpuInterop("GPUI Windows window did not lend an ID3D11Device".into())
            })?;
        if self
            .bridge
            .as_ref()
            .is_some_and(|bridge| bridge.matches_device(&device))
        {
            return Ok(());
        }
        if let Some(mut stale) = self.bridge.take() {
            stale.shutdown(&mut self.mpv);
        }
        self.bridge = Some(WindowsBridge::new(device, &mut self.mpv)?);
        Ok(())
    }

    #[cfg(target_os = "windows")]
    fn draw_platform(
        &mut self,
        gpu: &mut GpuCanvasContext<'_, '_>,
        width: u32,
        height: u32,
    ) -> Result<bool, DesktopError> {
        let bridge = self.bridge.as_mut().ok_or_else(|| {
            DesktopError::GpuInterop("Windows D3D11 bridge not initialized".into())
        })?;
        let (surface, changed) = bridge.draw(&self.mpv, width, height)?;
        if self.state.loaded && self.state.has_video {
            gpu.paint_surface(surface);
        }
        Ok(changed)
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Resolve the `alang` value applied to `libmpv` before `loadfile`.
///
/// Prioritizes an explicit failover/version-switch `continuation.audio_language`
/// ahead of profile preferences while deduplicating tags, or returns `""` to clear
/// stale preferences when neither is set.
fn effective_stream_alang(
    continuation: Option<&PlaybackContinuation>,
    profile_alang: Option<&str>,
) -> String {
    let cont_alang = continuation
        .and_then(|c| c.audio_language.as_deref())
        .and_then(|lang| format_mpv_alang(&[lang.to_owned()], false, false));
    match (cont_alang, profile_alang.filter(|s| !s.is_empty())) {
        (Some(cont), Some(pref)) => {
            let mut out: Vec<&str> = cont.split(',').collect();
            for tag in pref.split(',') {
                if !tag.is_empty() && !out.contains(&tag) {
                    out.push(tag);
                }
            }
            out.join(",")
        }
        (Some(cont), None) => cont,
        (None, Some(pref)) => pref.to_owned(),
        (None, None) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effective_stream_alang_respects_continuation_and_clears_when_empty() {
        assert_eq!(effective_stream_alang(None, None), "");
        assert_eq!(effective_stream_alang(None, Some("")), "");
        assert_eq!(
            effective_stream_alang(None, Some("ja,jpn,en,eng")),
            "ja,jpn,en,eng"
        );

        let mut cont = PlaybackContinuation::default();
        cont.record_tracks(Some("eng"), None, None);
        assert_eq!(
            effective_stream_alang(Some(&cont), Some("ja,jpn,en,eng")),
            "eng,en,ja,jpn"
        );
        assert_eq!(effective_stream_alang(Some(&cont), None), "eng,en");

        let mut cont_ja = PlaybackContinuation::default();
        cont_ja.record_tracks(Some("ja"), None, None);
        assert_eq!(
            effective_stream_alang(Some(&cont_ja), Some("ja,jpn,en,eng")),
            "ja,jpn,en,eng"
        );
    }
}
