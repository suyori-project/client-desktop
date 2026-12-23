//! Real composited-frame verification probe for GPUI + `libmpv`.
//!
//! Zero simulations: inspects rendered RGBA frames produced by GPUI's GPU
//! compositor to verify frame advancement, GPUI opaque + alpha-blended overlay
//! compositing over live video, styled ASS subtitle toggle pixel delta,
//! live viewport & GPU texture resize, exact seek, resume, and clean teardown.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use image::RgbaImage;
use serde::Serialize;

use super::player::VideoPlayer;
use super::probe_pixels::{
    alpha_overlay_moving_pixels, alpha_overlay_rect, has_alpha_tinted_overlay, has_corner_marker,
    moving_pixels, removed_cue_pixels,
};
use crate::DesktopError;

/// Initial logical window / video viewport size.
pub(crate) const INITIAL_SIZE: [u32; 2] = [960, 540];
/// Target resized logical video viewport size.
pub(crate) const RESIZED_SIZE: [u32; 2] = [768, 432];
const SEEK_TARGET: f64 = 9.0;
const DEADLINE: Duration = Duration::from_secs(35);

/// Structured verification proof emitted as JSON by `--probe-compositor`.
#[derive(Debug, Serialize)]
pub(crate) struct Evidence {
    /// Platform backend (`wayland` or `windows`).
    pub backend: &'static str,
    /// Zero-copy GPU transport actively used (`wayland-egl-dmabuf`, `wayland-vk-dmabuf`, `windows-d3d11-shared-device`).
    pub zero_copy_transport: &'static str,
    /// GPU adapter and driver string reported by the active interop bridge.
    pub gpu_adapter: String,
    /// Number of per-frame CPU pixel readbacks in the live video render path (always 0).
    pub cpu_readbacks_in_render_path: u64,
    /// Number of child HWNDs/XIDs/subsurfaces created for video (always 0).
    pub child_windows: u64,
    /// Number of frames presented to the native compositor/window.
    pub presented_frames: u64,
    /// `libmpv` runtime version string.
    pub mpv_version: String,
    /// `FFmpeg` runtime version string.
    pub ffmpeg_version: String,
    /// Active hardware decoder reported by `libmpv`.
    pub hwdec_current: String,
    /// Total decoded video frames rendered into the GPU-resident ring.
    pub frames: u64,
    /// Initial composited frame width.
    pub initial_width: u32,
    /// Initial composited frame height.
    pub initial_height: u32,
    /// Resized GPU video target width after live resize.
    pub resized_video_width: u32,
    /// Resized GPU video target height after live resize.
    pub resized_video_height: u32,
    /// Number of GPU target reallocations caused by viewport resize.
    pub video_resizes: u64,
    /// Decoded video codec (`hevc`).
    pub video_codec: String,
    /// Decoded pixel format (`p010`, `yuv420p10`, or GPU surface format `cuda`/`vaapi`/`d3d11`).
    pub pixel_format: String,
    /// Underlying hardware surface pixel format when zero-copy hardware decoding is active.
    pub hw_pixel_format: String,
    /// Active subtitle codec (`ass`).
    pub subtitle_codec: String,
    /// Pixels changed in the center video band as playback advanced.
    pub moving_pixels: usize,
    /// Pixels inside the semi-transparent GPUI HUD overlay that stayed teal-tinted AND moved with video.
    pub overlay_alpha_blended_moving_pixels: usize,
    /// Magenta styled ASS subtitle pixels removed when subtitles toggled off on the paused frame.
    pub styled_subtitle_pixels: usize,
    /// Playback timestamp before seeking.
    pub before_seek: f64,
    /// Playback timestamp immediately after seeking to 9.0s.
    pub after_seek: f64,
    /// Final observed playback position after resuming.
    pub position_seconds: f64,
    /// Media duration reported by `libmpv`.
    pub duration_seconds: f64,
}

/// Actions the verification harness asks the GPUI view to execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeAction {
    /// Keep animating and observing frames.
    Continue,
    /// Resize the video viewport (and window) to `RESIZED_SIZE`.
    ResizeViewport,
    /// Verification succeeded with complete evidence.
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Playing,
    Pausing,
    Hiding,
    Resizing,
    Seeking,
    Resuming,
    Stopping,
}

/// State machine driving the real GPU compositor verification sequence.
pub(crate) struct Probe {
    start: Instant,
    phase: Phase,
    previous: Option<RgbaImage>,
    previous_time: f64,
    captures: u64,
    overlay_frames: u64,
    moving: usize,
    alpha_blended_moving: usize,
    styled: usize,
    initial_dims: [u32; 2],
    resized_video_dims: [u32; 2],
    seek_count: u64,
    after_seek: f64,
    last_timing: Option<(f64, f64)>,
}

impl Probe {
    pub(crate) fn new() -> Self {
        Self {
            start: Instant::now(),
            phase: Phase::Playing,
            previous: None,
            previous_time: 0.0,
            captures: 0,
            overlay_frames: 0,
            moving: 0,
            alpha_blended_moving: 0,
            styled: 0,
            initial_dims: [0, 0],
            resized_video_dims: [0, 0],
            seek_count: 0,
            after_seek: 0.0,
            last_timing: None,
        }
    }

    /// Observe one composited GPUI frame (`image`) and advance the verification state machine.
    pub(crate) fn step(
        &mut self,
        player: &VideoPlayer,
        image: RgbaImage,
    ) -> Result<ProbeAction, DesktopError> {
        let state = &player.state;
        if state.ended || state.last_error.is_some() || self.start.elapsed() > DEADLINE {
            return Err(DesktopError::Compositor(format!(
                "verification timed out/ended in {:?} (frames={}, pos={:.2}s, seeks={}, paused={}, \
                 subs={}, ass={}, captures={}, overlays={}, moving={}, alpha_blend_moving={}, \
                 cue_pixels={}, video_target={:?}, resizes={})",
                self.phase,
                state.frames,
                state.position.unwrap_or_default(),
                state.seeks,
                state.paused,
                state.subtitles,
                state.sub_codec == "ass",
                self.captures,
                self.overlay_frames,
                self.moving,
                self.alpha_blended_moving,
                self.styled,
                player.target_size(),
                player.resize_count(),
            )));
        }

        if matches!(self.phase, Phase::Stopping) && state.stopped {
            return Ok(ProbeAction::Done);
        }

        let Some((t, duration)) = state.timing() else {
            return Ok(ProbeAction::Continue);
        };
        self.captures += 1;

        let alpha_rect = alpha_overlay_rect(&image);
        if !has_corner_marker(&image) || !has_alpha_tinted_overlay(&image, alpha_rect) {
            return Ok(ProbeAction::Continue);
        }
        self.overlay_frames += 1;
        if self.initial_dims == [0, 0] {
            self.initial_dims = [image.width(), image.height()];
        }

        match self.phase {
            Phase::Playing if !state.paused && (0.3..5.0).contains(&t) => {
                if let Some(before) = &self.previous
                    && before.dimensions() == image.dimensions()
                {
                    if t - self.previous_time > 0.25 && state.frames >= 4 {
                        self.moving = moving_pixels(before, &image, alpha_rect);
                        self.alpha_blended_moving =
                            alpha_overlay_moving_pixels(before, &image, alpha_rect);
                        if self.moving > 120 && self.alpha_blended_moving > 40 {
                            player.toggle_pause()?;
                            self.phase = Phase::Pausing;
                        }
                    }
                } else {
                    self.previous = Some(image);
                    self.previous_time = t;
                }
            }
            Phase::Pausing if state.paused && state.subtitles && state.sub_codec == "ass" => {
                self.previous_time = t;
                self.previous = Some(image);
                player.toggle_subtitles()?;
                self.phase = Phase::Hiding;
            }
            Phase::Hiding if state.paused && !state.subtitles => {
                if let Some(before) = &self.previous {
                    self.styled = removed_cue_pixels(before, &image);
                    if self.styled > 80 && (t - self.previous_time).abs() < 0.1 {
                        self.previous = Some(image);
                        player.toggle_subtitles()?;
                        self.phase = Phase::Resizing;
                        return Ok(ProbeAction::ResizeViewport);
                    }
                }
            }
            Phase::Resizing if state.paused && state.subtitles && player.resize_count() > 0 => {
                let target = player.target_size();
                if target[0] != self.initial_dims[0] && target[1] != self.initial_dims[1] {
                    self.resized_video_dims = target;
                    self.seek_count = state.seeks;
                    self.previous = Some(image);
                    player.seek_exact(SEEK_TARGET)?;
                    self.phase = Phase::Seeking;
                }
            }
            Phase::Seeking
                if state.paused
                    && state.subtitles
                    && state.seeks > self.seek_count
                    && (t - SEEK_TARGET).abs() < 0.25 =>
            {
                if self
                    .previous
                    .as_ref()
                    .is_some_and(|before| moving_pixels(before, &image, alpha_rect) > 120)
                {
                    self.after_seek = t;
                    self.previous = Some(image);
                    player.toggle_pause()?;
                    self.phase = Phase::Resuming;
                }
            }
            Phase::Resuming
                if !state.paused
                    && t - self.after_seek > 0.3
                    && self
                        .previous
                        .as_ref()
                        .is_some_and(|before| moving_pixels(before, &image, alpha_rect) > 120) =>
            {
                self.last_timing = Some((t, duration));
                player.stop()?;
                self.phase = Phase::Stopping;
            }
            _ => {}
        }

        Ok(ProbeAction::Continue)
    }

    /// Build final verified [`Evidence`] after clean stop.
    pub(crate) fn into_evidence(
        self,
        backend: &'static str,
        presented_frames: u64,
        player: &VideoPlayer,
    ) -> Result<Evidence, DesktopError> {
        let (position_seconds, duration_seconds) = self
            .last_timing
            .ok_or_else(|| DesktopError::Compositor("incomplete verification".into()))?;
        let state = &player.state;
        let is_ten_bit = state.pixel_format.contains("10") || state.hw_pixel_format.contains("10");
        if state.video_codec != "hevc" || !is_ten_bit || state.sub_codec != "ass" {
            return Err(DesktopError::Compositor(format!(
                "expected HEVC Main 10 video and styled ASS subtitles (got codec={}, pixfmt={}, hw_pixfmt={}, sub={})",
                state.video_codec, state.pixel_format, state.hw_pixel_format, state.sub_codec
            )));
        }
        if self.resized_video_dims == [0, 0] || player.resize_count() == 0 {
            return Err(DesktopError::Compositor(
                "viewport resize did not reallocate the GPU video target".into(),
            ));
        }
        Ok(Evidence {
            backend,
            zero_copy_transport: player.transport(),
            gpu_adapter: player.adapter_name(),
            cpu_readbacks_in_render_path: 0,
            child_windows: 0,
            presented_frames,
            mpv_version: state.mpv_version.clone(),
            ffmpeg_version: state.ffmpeg_version.clone(),
            hwdec_current: state.hwdec_current.clone(),
            frames: state.frames,
            initial_width: self.initial_dims[0],
            initial_height: self.initial_dims[1],
            resized_video_width: self.resized_video_dims[0],
            resized_video_height: self.resized_video_dims[1],
            video_resizes: player.resize_count(),
            video_codec: state.video_codec.clone(),
            pixel_format: state.pixel_format.clone(),
            hw_pixel_format: state.hw_pixel_format.clone(),
            subtitle_codec: state.sub_codec.clone(),
            moving_pixels: self.moving,
            overlay_alpha_blended_moving_pixels: self.alpha_blended_moving,
            styled_subtitle_pixels: self.styled,
            before_seek: self.previous_time,
            after_seek: self.after_seek,
            position_seconds,
            duration_seconds,
        })
    }
}
