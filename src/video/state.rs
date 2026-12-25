//! Playback state derived exclusively from `libmpv` property and lifecycle events.

#![forbid(unsafe_code)]

use serde::Deserialize;
use suyori_client_core::playback::{PlaybackContinuation, resolve_media_url};
use url::{Host, Url};

use super::abi::{FORMAT_DOUBLE, FORMAT_FLAG, FORMAT_INT64, FORMAT_STRING};
use crate::DesktopError;
use crate::app::PlaybackProgress;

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
    ("sub-ass-override", "no"),
    ("subs-fallback", "yes"),
    ("embeddedfonts", "yes"),
    ("sub-auto", "no"),
    ("audio-file-auto", "no"),
    ("osc", "no"),
    ("osd-level", "0"),
    ("audio-fallback-to-null", "yes"),
    ("tls-verify", "yes"),
];

/// Observed `libmpv` properties mirrored into [`MpvState`].
pub(crate) const PROPERTIES: &[(&str, i32)] = &[
    ("mpv-version", FORMAT_STRING),
    ("ffmpeg-version", FORMAT_STRING),
    ("time-pos", FORMAT_DOUBLE),
    ("duration", FORMAT_DOUBLE),
    ("demuxer-cache-duration", FORMAT_DOUBLE),
    ("pause", FORMAT_FLAG),
    ("paused-for-cache", FORMAT_FLAG),
    ("volume", FORMAT_DOUBLE),
    ("mute", FORMAT_FLAG),
    ("speed", FORMAT_DOUBLE),
    ("sub-visibility", FORMAT_FLAG),
    ("sub-delay", FORMAT_DOUBLE),
    ("sub-ass-override", FORMAT_STRING),
    ("deband", FORMAT_FLAG),
    ("current-tracks/sub/codec", FORMAT_STRING),
    ("video-format", FORMAT_STRING),
    ("video-params/pixelformat", FORMAT_STRING),
    ("video-params/hw-pixelformat", FORMAT_STRING),
    ("video-params/w", FORMAT_DOUBLE),
    ("video-params/h", FORMAT_DOUBLE),
    ("audio-codec-name", FORMAT_STRING),
    ("audio-params/channel-count", FORMAT_INT64),
    ("hwdec-current", FORMAT_STRING),
    ("frame-drop-count", FORMAT_INT64),
    ("track-list/count", FORMAT_INT64),
    ("current-tracks/audio/id", FORMAT_INT64),
    ("current-tracks/sub/id", FORMAT_INT64),
    ("aid", FORMAT_STRING),
    ("sid", FORMAT_STRING),
];

/// Track category enumerated from `libmpv`'s `track-list` JSON property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MpvTrackKind {
    Audio,
    Subtitle,
    Video,
}

/// Embedded or external media track reported by `libmpv`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MpvTrack {
    pub id: i64,
    pub kind: MpvTrackKind,
    pub title: String,
    pub lang: String,
    pub codec: String,
    pub selected: bool,
    pub external: bool,
}

#[derive(Deserialize)]
struct RawMpvTrack {
    id: i64,
    #[serde(rename = "type")]
    track_type: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    lang: String,
    #[serde(default)]
    codec: String,
    #[serde(default)]
    selected: bool,
    #[serde(default)]
    external: bool,
}

/// Parse `libmpv`'s `track-list` JSON payload into typed audio/subtitle tracks.
pub(crate) fn parse_track_list(json: &str) -> Vec<MpvTrack> {
    let Ok(raw) = serde_json::from_str::<Vec<RawMpvTrack>>(json) else {
        return Vec::new();
    };
    raw.into_iter()
        .filter_map(|t| {
            let kind = match t.track_type.as_str() {
                "audio" => MpvTrackKind::Audio,
                "sub" => MpvTrackKind::Subtitle,
                "video" => MpvTrackKind::Video,
                _ => return None,
            };
            Some(MpvTrack {
                id: t.id,
                kind,
                title: t.title,
                lang: t.lang,
                codec: t.codec,
                selected: t.selected,
                external: t.external,
            })
        })
        .collect()
}

/// Snapshot of live `libmpv` state updated strictly by polling `mpv_wait_event`.
#[derive(Debug, Clone)]
pub(crate) struct MpvState {
    pub mpv_version: String,
    pub ffmpeg_version: String,
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub cache_duration: f64,
    pub paused: bool,
    pub buffering: bool,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub subtitles: bool,
    pub sub_delay: f64,
    pub ass_override: bool,
    pub deband: bool,
    pub sub_codec: String,
    pub video_codec: String,
    pub video_width: u32,
    pub video_height: u32,
    pub audio_codec: String,
    pub audio_channels: u32,
    pub pixel_format: String,
    pub hw_pixel_format: String,
    pub hwdec_current: String,
    pub dropped_frames: u64,
    pub tracks: Vec<MpvTrack>,
    pub tracks_dirty: bool,
    pub loaded: bool,
    pub ended: bool,
    pub stopped: bool,
    pub last_error: Option<i32>,
    pub seeking: bool,
    pub seeks: u64,
    pub frames: u64,
    pub has_video: bool,
}

impl Default for MpvState {
    fn default() -> Self {
        Self {
            mpv_version: String::new(),
            ffmpeg_version: String::new(),
            position: None,
            duration: None,
            cache_duration: 0.0,
            paused: false,
            buffering: false,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            subtitles: true,
            sub_delay: 0.0,
            ass_override: false,
            deband: false,
            sub_codec: String::new(),
            video_codec: String::new(),
            video_width: 0,
            video_height: 0,
            audio_codec: String::new(),
            audio_channels: 0,
            pixel_format: String::new(),
            hw_pixel_format: String::new(),
            hwdec_current: String::new(),
            dropped_frames: 0,
            tracks: Vec::new(),
            tracks_dirty: false,
            loaded: false,
            ended: false,
            stopped: false,
            last_error: None,
            seeking: false,
            seeks: 0,
            frames: 0,
            has_video: false,
        }
    }
}

impl MpvState {
    /// Apply a string property update from `libmpv`.
    pub(crate) fn text(&mut self, property: &[u8], value: &str) {
        match property {
            b"mpv-version" => self.mpv_version = value.to_owned(),
            b"ffmpeg-version" => self.ffmpeg_version = value.to_owned(),
            b"current-tracks/sub/codec" => self.sub_codec = value.to_owned(),
            b"video-format" => self.video_codec = value.to_owned(),
            b"audio-codec-name" => self.audio_codec = value.to_owned(),
            b"video-params/pixelformat" => self.pixel_format = value.to_owned(),
            b"video-params/hw-pixelformat" => self.hw_pixel_format = value.to_owned(),
            b"hwdec-current" => self.hwdec_current = value.to_owned(),
            b"sub-ass-override" => self.ass_override = matches!(value, "force" | "strip"),
            b"aid" | b"sid" => self.tracks_dirty = true,
            _ => {}
        }
    }

    /// Apply a boolean flag property update from `libmpv`.
    pub(crate) fn flag(&mut self, property: &[u8], value: bool) {
        match property {
            b"pause" => self.paused = value,
            b"paused-for-cache" => self.buffering = value,
            b"mute" => self.muted = value,
            b"sub-visibility" => self.subtitles = value,
            b"deband" => self.deband = value,
            _ => {}
        }
    }

    /// Apply an integer property update from `libmpv`.
    pub(crate) fn int(&mut self, property: &[u8], value: i64) {
        match property {
            b"frame-drop-count" if value >= 0 => self.dropped_frames = value as u64,
            b"audio-params/channel-count" if value >= 0 => self.audio_channels = value as u32,
            b"track-list/count" | b"current-tracks/audio/id" | b"current-tracks/sub/id" => {
                self.tracks_dirty = true
            }
            _ => {}
        }
    }

    /// Apply a floating-point property update from `libmpv`.
    pub(crate) fn number(&mut self, property: &[u8], value: f64) {
        if !value.is_finite() {
            return;
        }
        match property {
            b"sub-delay" => self.sub_delay = value,
            _ if value < 0.0 => {}
            b"time-pos" => self.position = Some(value),
            b"duration" if value > 0.0 => self.duration = Some(value),
            b"demuxer-cache-duration" => self.cache_duration = value,
            b"volume" => self.volume = value.clamp(0.0, 130.0),
            b"speed" if value > 0.0 => self.speed = value,
            b"video-params/w" => {
                self.has_video = value > 0.0;
                self.video_width = value.round() as u32;
            }
            b"video-params/h" => self.video_height = value.round() as u32,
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

    /// Return structured [`PlaybackProgress`] once video frames are decoded and settled.
    pub(crate) fn progress(&self) -> Option<PlaybackProgress> {
        let (position_seconds, duration_seconds) = self.timing()?;
        Some(PlaybackProgress {
            position_seconds,
            duration_seconds,
            paused: self.paused,
        })
    }

    /// Snapshot current playback position and selected audio/subtitle tracks for failover.
    pub(crate) fn active_continuation(&self) -> PlaybackContinuation {
        let mut continuation = PlaybackContinuation::default();
        if let Some(pos) = self.position.filter(|p| p.is_finite() && *p >= 0.0) {
            let _ = continuation.record_position(pos);
        }
        let audio_lang = self
            .tracks
            .iter()
            .find(|t| t.kind == MpvTrackKind::Audio && t.selected)
            .map(|t| t.lang.as_str());
        let sub = if self.subtitles {
            self.tracks
                .iter()
                .find(|t| t.kind == MpvTrackKind::Subtitle && t.selected)
        } else {
            None
        };
        let sub_lang = sub.map(|t| t.lang.as_str());
        let sub_title = sub.map(|t| t.title.as_str());
        continuation.record_tracks(audio_lang, sub_lang, sub_title);
        continuation
    }

    /// Find a matching audio track ID by language tag (case-insensitive).
    pub(crate) fn find_matching_audio_track(&self, language: &str) -> Option<i64> {
        let wanted = language.trim();
        if wanted.is_empty() {
            return None;
        }
        self.tracks
            .iter()
            .find(|t| t.kind == MpvTrackKind::Audio && t.lang.eq_ignore_ascii_case(wanted))
            .map(|t| t.id)
    }

    /// Find a matching subtitle track ID by language tag and/or title (case-insensitive).
    pub(crate) fn find_matching_subtitle_track(
        &self,
        language: Option<&str>,
        title_or_id: Option<&str>,
    ) -> Option<i64> {
        let wanted_title = title_or_id.map(str::trim).filter(|s| !s.is_empty());
        let wanted_lang = language.map(str::trim).filter(|s| !s.is_empty());
        if let Some(title) = wanted_title
            && let Some(track) = self.tracks.iter().find(|t| {
                t.kind == MpvTrackKind::Subtitle
                    && t.title.eq_ignore_ascii_case(title)
                    && wanted_lang.is_none_or(|lang| t.lang.eq_ignore_ascii_case(lang))
            })
        {
            return Some(track.id);
        }
        wanted_lang.and_then(|lang| {
            self.tracks
                .iter()
                .find(|t| t.kind == MpvTrackKind::Subtitle && t.lang.eq_ignore_ascii_case(lang))
                .map(|t| t.id)
        })
    }

    /// Reset per-file fields while preserving process-wide runtime versions and user settings.
    pub(crate) fn reset_for_load(&mut self) {
        *self = Self {
            mpv_version: std::mem::take(&mut self.mpv_version),
            ffmpeg_version: std::mem::take(&mut self.ffmpeg_version),
            volume: self.volume,
            muted: self.muted,
            speed: self.speed,
            subtitles: self.subtitles,
            ass_override: self.ass_override,
            deband: self.deband,
            ..Self::default()
        };
    }
}

/// Validate a server-mediated `/media/` stream or asset URL against `server_origin`.
///
/// Rejects cross-origin URLs, non-`/media/` paths, `file://` URLs, credentials,
/// path traversal, and plaintext HTTP targeting non-loopback hosts. Upstream
/// provider headers are never accepted or forwarded.
pub(crate) fn validate_relay_media_url(
    server_origin: &str,
    media_url: &str,
) -> Result<String, DesktopError> {
    let rejected = || DesktopError::Mpv("invalid server-mediated /media/ URL".into());
    let resolved = resolve_media_url(server_origin, media_url).map_err(|_| rejected())?;
    let parsed = Url::parse(&resolved).map_err(|_| rejected())?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(rejected());
    }
    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback_host(parsed.host()) => {}
        _ => return Err(rejected()),
    }
    Ok(resolved)
}

fn is_loopback_host(host: Option<Host<&str>>) -> bool {
    match host {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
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
        assert!(OPTIONS.contains(&("sub-ass-override", "no")));
        assert!(OPTIONS.contains(&("embeddedfonts", "yes")));
        assert!(!OPTIONS.iter().any(|(k, _)| *k == "wid"));

        let mut state = MpvState::default();
        state.text(b"sub-ass-override", "no");
        assert!(!state.ass_override);
        state.text(b"sub-ass-override", "scale");
        assert!(!state.ass_override);
        state.text(b"sub-ass-override", "force");
        assert!(state.ass_override);
        state.text(b"sub-ass-override", "strip");
        assert!(state.ass_override);
    }

    #[test]
    fn accepts_same_origin_media_relay_and_rejects_upstream_or_local_urls() {
        let origin = "https://suyori.example.org";
        assert_eq!(
            validate_relay_media_url(origin, "/media/streams/ticket-1").ok(),
            Some("https://suyori.example.org/media/streams/ticket-1".to_owned())
        );
        assert_eq!(
            validate_relay_media_url(origin, "https://suyori.example.org/media/assets/sub.ass")
                .ok(),
            Some("https://suyori.example.org/media/assets/sub.ass".to_owned())
        );
        assert_eq!(
            validate_relay_media_url("http://127.0.0.1:8080", "/media/streams/local-ticket").ok(),
            Some("http://127.0.0.1:8080/media/streams/local-ticket".to_owned())
        );

        for rejected in [
            "file:///tmp/test.mkv",
            "https://cdn.example.org/media/streams/ticket-1",
            "https://suyori.example.org/direct/film.mkv",
            "http://suyori.example.org/media/streams/ticket-1",
            "/media/../etc/passwd",
        ] {
            assert!(
                validate_relay_media_url(origin, rejected).is_err(),
                "expected rejection for {rejected}"
            );
        }
        assert!(
            validate_relay_media_url("http://remote.example.org", "/media/streams/ticket-1")
                .is_err()
        );
    }

    #[test]
    fn continuation_captures_and_matches_selected_tracks() {
        let mut state = MpvState {
            position: Some(142.5),
            subtitles: true,
            tracks: vec![
                MpvTrack {
                    id: 1,
                    kind: MpvTrackKind::Audio,
                    title: "Japanese".to_owned(),
                    lang: "jpn".to_owned(),
                    codec: "aac".to_owned(),
                    selected: false,
                    external: false,
                },
                MpvTrack {
                    id: 2,
                    kind: MpvTrackKind::Audio,
                    title: "English".to_owned(),
                    lang: "eng".to_owned(),
                    codec: "aac".to_owned(),
                    selected: true,
                    external: false,
                },
                MpvTrack {
                    id: 1,
                    kind: MpvTrackKind::Subtitle,
                    title: "Signs & Songs".to_owned(),
                    lang: "eng".to_owned(),
                    codec: "ass".to_owned(),
                    selected: true,
                    external: false,
                },
            ],
            ..MpvState::default()
        };
        let cont = state.active_continuation();
        assert_eq!(cont.position_seconds, 142.5);
        assert_eq!(cont.audio_language.as_deref(), Some("eng"));
        assert_eq!(cont.subtitle_language.as_deref(), Some("eng"));
        assert_eq!(cont.subtitle_track_id.as_deref(), Some("Signs & Songs"));
        assert_eq!(state.find_matching_audio_track("ENG"), Some(2));
        assert_eq!(
            state.find_matching_subtitle_track(Some("eng"), Some("Signs & Songs")),
            Some(1)
        );
        state.subtitles = false;
        assert!(state.active_continuation().subtitle_language.is_none());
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
