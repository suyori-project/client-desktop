//! Playback state derived exclusively from `libmpv` property and lifecycle events.

#![forbid(unsafe_code)]

use super::abi::{FORMAT_DOUBLE, FORMAT_FLAG, FORMAT_STRING};

/// Baseline `libmpv` options enforcing `vo=libmpv`, `hwdec=auto-safe`, and ASS/embedded fonts.
pub(crate) const OPTIONS: &[(&str, &str)] = &[
    ("config", "no"),
    ("load-scripts", "no"),
    ("ytdl", "no"),
    ("terminal", "no"),
    ("vo", "libmpv"),
    // Use eight-tap kernels to avoid uninitialized six-tap padding regressions
    // in older libmpv builds (mpv-player/mpv#18540).
    ("scale", "spline64"),
    ("cscale", "spline64"),
    ("dscale", "spline64"),
    ("hwdec", "auto-safe"),
    ("sub-ass", "yes"),
    ("subs-fallback", "yes"),
    ("embeddedfonts", "yes"),
    ("sub-auto", "no"),
    ("audio-file-auto", "no"),
    ("osc", "no"),
    ("osd-level", "0"),
    ("tls-verify", "yes"),
];

/// Observed `libmpv` properties mirrored into [`MpvState`].
pub(crate) const PROPERTIES: &[(&str, i32)] = &[
    ("mpv-version", FORMAT_STRING),
    ("ffmpeg-version", FORMAT_STRING),
    ("time-pos", FORMAT_DOUBLE),
    ("duration", FORMAT_DOUBLE),
    ("pause", FORMAT_FLAG),
    ("sub-visibility", FORMAT_FLAG),
    ("current-tracks/sub/codec", FORMAT_STRING),
    ("video-format", FORMAT_STRING),
    ("video-params/pixelformat", FORMAT_STRING),
    ("video-params/hw-pixelformat", FORMAT_STRING),
    ("video-params/w", FORMAT_DOUBLE),
    ("hwdec-current", FORMAT_STRING),
];

/// Snapshot of live `libmpv` state updated strictly by polling `mpv_wait_event`.
#[derive(Debug, Default)]
pub(crate) struct MpvState {
    pub mpv_version: String,
    pub ffmpeg_version: String,
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub paused: bool,
    pub subtitles: bool,
    pub sub_codec: String,
    pub video_codec: String,
    pub pixel_format: String,
    pub hw_pixel_format: String,
    pub hwdec_current: String,
    pub loaded: bool,
    pub ended: bool,
    pub stopped: bool,
    pub seeking: bool,
    pub seeks: u64,
    pub frames: u64,
    pub has_video: bool,
}

impl MpvState {
    /// Apply a string property update from `libmpv`.
    pub(crate) fn text(&mut self, property: &[u8], value: &str) {
        match property {
            b"mpv-version" => self.mpv_version = value.to_owned(),
            b"ffmpeg-version" => self.ffmpeg_version = value.to_owned(),
            b"current-tracks/sub/codec" => self.sub_codec = value.to_owned(),
            b"video-format" => self.video_codec = value.to_owned(),
            b"video-params/pixelformat" => self.pixel_format = value.to_owned(),
            b"video-params/hw-pixelformat" => self.hw_pixel_format = value.to_owned(),
            b"hwdec-current" => self.hwdec_current = value.to_owned(),
            _ => {}
        }
    }

    /// Apply a boolean flag property update from `libmpv`.
    pub(crate) fn flag(&mut self, property: &[u8], value: bool) {
        match property {
            b"pause" => self.paused = value,
            b"sub-visibility" => self.subtitles = value,
            _ => {}
        }
    }

    /// Apply a floating-point property update from `libmpv`.
    pub(crate) fn number(&mut self, property: &[u8], value: f64) {
        if !value.is_finite() || value < 0.0 {
            return;
        }
        match property {
            b"time-pos" => self.position = Some(value),
            b"duration" if value > 0.0 => self.duration = Some(value),
            b"video-params/w" => self.has_video = value > 0.0,
            _ => {}
        }
    }

    /// Return current `(position, duration)` once video frames are decoded and not mid-seek.
    pub(crate) fn timing(&self) -> Option<(f64, f64)> {
        if !self.loaded || !self.has_video || self.frames == 0 || self.seeking {
            return None;
        }
        Some((self.position?, self.duration?))
    }

    /// Reset per-file fields while preserving process-wide runtime versions.
    pub(crate) fn reset_for_load(&mut self) {
        *self = Self {
            mpv_version: std::mem::take(&mut self.mpv_version),
            ffmpeg_version: std::mem::take(&mut self.ffmpeg_version),
            subtitles: self.subtitles,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_enforce_vo_libmpv_hwdec_and_ass_subtitles() {
        assert!(OPTIONS.contains(&("vo", "libmpv")));
        assert!(OPTIONS.contains(&("hwdec", "auto-safe")));
        assert!(OPTIONS.contains(&("sub-ass", "yes")));
        assert!(OPTIONS.contains(&("embeddedfonts", "yes")));
        assert!(!OPTIONS.iter().any(|(k, _)| *k == "wid"));
    }

    #[test]
    fn timing_requires_decoded_frames_and_settled_seek() {
        let mut state = MpvState::default();
        state.number(b"time-pos", 1.5);
        state.number(b"duration", 12.0);
        assert!(state.timing().is_none());

        state.loaded = true;
        state.has_video = true;
        state.frames = 1;
        assert_eq!(state.timing(), Some((1.5, 12.0)));

        state.seeking = true;
        assert!(state.timing().is_none());
    }
}
