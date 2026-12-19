//! Player state is derived exclusively from libmpv events.

#![forbid(unsafe_code)]

use std::path::Path;

use eframe::egui::{self, Color32, Rect};
use suyori_contracts::suyori::plugin::v1::MediaStreamDescriptor;
use url::Url;

use super::abi::{DOUBLE, FLAG, STRING};
use crate::DesktopError;
use crate::app::PlaybackProgress;
use crate::mpv_render::Renderer;

pub(crate) const OPTIONS: &[(&str, &str)] = &[
    ("config", "no"),
    ("load-scripts", "no"),
    ("ytdl", "no"),
    ("terminal", "no"),
    ("vo", "libmpv"),
    // Use eight-tap kernels. Older libmpv releases can leave padding in
    // the six-tap scaler table uninitialized and produce all-black frames
    // (mpv-player/mpv#18540). Keep high-precision conversion enabled.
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

pub(crate) const PROPERTIES: &[(&str, i32)] = &[
    ("mpv-version", STRING),
    ("ffmpeg-version", STRING),
    ("time-pos", DOUBLE),
    ("duration", DOUBLE),
    ("pause", FLAG),
    ("volume", DOUBLE),
    ("sub-visibility", FLAG),
    ("current-tracks/sub/codec", STRING),
    ("video-format", STRING),
    ("video-params/pixelformat", STRING),
    ("video-params/w", DOUBLE),
];

#[derive(Default)]
pub(crate) struct State {
    pub mpv_version: String,
    pub ffmpeg_version: String,
    pub position: Option<f64>,
    pub duration: Option<f64>,
    pub paused: bool,
    pub volume: Option<f64>,
    pub subtitles: bool,
    pub sub_codec: String,
    pub video_codec: String,
    pub pixel_format: String,
    pub loaded: bool,
    pub ended: bool,
    pub stopped: bool,
    pub seeking: bool,
    pub seeks: u64,
    pub frames: u64,
    pub has_video: bool,
}

impl State {
    pub(crate) fn text(&mut self, property: &[u8], value: &str) {
        match property {
            b"mpv-version" => self.mpv_version = value.to_owned(),
            b"ffmpeg-version" => self.ffmpeg_version = value.to_owned(),
            b"current-tracks/sub/codec" => self.sub_codec = value.to_owned(),
            b"video-format" => self.video_codec = value.to_owned(),
            b"video-params/pixelformat" => self.pixel_format = value.to_owned(),
            _ => {}
        }
    }

    pub(crate) fn flag(&mut self, property: &[u8], value: bool) {
        match property {
            b"pause" => self.paused = value,
            b"sub-visibility" => self.subtitles = value,
            _ => {}
        }
    }

    pub(crate) fn number(&mut self, property: &[u8], value: f64) {
        if !value.is_finite() || value < 0.0 {
            return;
        }
        match property {
            b"time-pos" => self.position = Some(value),
            b"duration" if value > 0.0 => self.duration = Some(value),
            b"volume" => self.volume = Some(value),
            b"video-params/w" => self.has_video = value > 0.0,
            _ => {}
        }
    }

    pub fn progress(&self) -> Option<PlaybackProgress> {
        if !self.loaded || !self.has_video || self.frames == 0 || self.seeking {
            return None;
        }
        Some(PlaybackProgress {
            position_seconds: self.position?,
            duration_seconds: self.duration?,
            paused: self.paused,
        })
    }
}

pub(crate) struct Player {
    engine: Renderer,
    pub state: State,
}

impl Player {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, DesktopError> {
        Ok(Self {
            engine: Renderer::new(cc)?,
            state: State::default(),
        })
    }

    pub fn trust_ca(&self, path: &Path) -> Result<(), DesktopError> {
        let file = path
            .to_str()
            .ok_or_else(|| DesktopError::Mpv("invalid CA path".into()))?;
        self.engine.command(&["set", "tls-ca-file", file])
    }

    pub fn local(&mut self, path: &Path) -> Result<(), DesktopError> {
        let path = path.canonicalize()?;
        if !path.is_file() {
            return Err(DesktopError::Mpv("expected a local media file".into()));
        }
        let file = path
            .to_str()
            .ok_or_else(|| DesktopError::Mpv("invalid media path".into()))?;
        self.load(file, "")
    }

    pub fn stream(&mut self, stream: &MediaStreamDescriptor) -> Result<(), DesktopError> {
        let headers = stream_headers(stream)?;
        self.load(&stream.stream_url, &headers)
    }

    fn load(&mut self, source: &str, headers: &str) -> Result<(), DesktopError> {
        self.engine.poll(&mut self.state)?;
        self.state = State {
            // Process-wide version properties are only sent once.
            mpv_version: std::mem::take(&mut self.state.mpv_version),
            ffmpeg_version: std::mem::take(&mut self.state.ffmpeg_version),
            volume: self.state.volume,
            subtitles: self.state.subtitles,
            ..State::default()
        };
        self.engine
            .command(&["set", "http-header-fields", headers])?;
        self.engine.command(&["set", "pause", "no"])?;
        self.engine.command(&["loadfile", source, "replace"])
    }

    pub fn stop(&self) -> Result<(), DesktopError> {
        self.engine.command(&["stop"])?;
        self.engine.command(&["set", "http-header-fields", ""])
    }

    pub fn seek(&self, position: f64) -> Result<(), DesktopError> {
        if !position.is_finite() || position < 0.0 {
            return Err(DesktopError::Mpv("invalid seek position".into()));
        }
        self.engine
            .command(&["seek", &position.to_string(), "absolute+exact"])
    }

    pub fn pause(&self) -> Result<(), DesktopError> {
        self.engine.command(&["cycle", "pause"])
    }

    pub fn toggle_subtitles(&self) -> Result<(), DesktopError> {
        self.engine.command(&["cycle", "sub-visibility"])
    }

    pub fn volume(&self, level: u8) -> Result<(), DesktopError> {
        self.engine
            .command(&["set", "volume", &level.min(100).to_string()])
    }

    pub fn paint(
        &mut self,
        ui: &egui::Ui,
        frame: &mut eframe::Frame,
        rect: Rect,
    ) -> Result<(), DesktopError> {
        self.engine.poll(&mut self.state)?;
        if !rect.is_positive() {
            return Ok(());
        }
        let pixels = rect.size() * ui.pixels_per_point();
        let size = [
            pixels.x.round().max(1.) as i32,
            pixels.y.round().max(1.) as i32,
        ];
        let (texture, changed) = self.engine.draw(frame, size)?;
        if changed && self.state.loaded && self.state.has_video {
            self.state.frames += 1;
        }
        if self.state.frames > 0 {
            let uv = Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.));
            ui.painter().image(texture, rect, uv, Color32::WHITE);
        }
        Ok(())
    }
}

fn stream_headers(stream: &MediaStreamDescriptor) -> Result<String, DesktopError> {
    let rejected = || DesktopError::Mpv("invalid media endpoint or headers".into());
    let url = Url::parse(&stream.stream_url).map_err(|_| rejected())?;
    if url.scheme() != "https"
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(rejected());
    }
    let mut headers = Vec::new();
    for (key, value) in &stream.required_headers {
        let key = http::HeaderName::try_from(key).map_err(|_| rejected())?;
        http::HeaderValue::try_from(value).map_err(|_| rejected())?;
        // mpv's option is a comma-separated string list.
        let escaped = value.replace('\\', "\\\\").replace(',', "\\,");
        headers.push(format!("{key}: {escaped}"));
    }
    Ok(headers.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_local_streams_and_header_injection() {
        let mut stream = MediaStreamDescriptor {
            stream_url: "file:///tmp/test.mkv".into(),
            ..Default::default()
        };
        assert!(stream_headers(&stream).is_err());
        stream.stream_url = "https://cdn.example/film".into();
        stream
            .required_headers
            .insert("x-version".into(), "one,two".into());
        assert_eq!(
            stream_headers(&stream).as_deref().ok(),
            Some("x-version: one\\,two")
        );
        stream
            .required_headers
            .insert("x-extra".into(), "x\r\ny: 2".into());
        assert!(stream_headers(&stream).is_err());
    }

    #[test]
    fn progress_waits_for_decoded_video_and_timing() {
        let mut state = State::default();
        state.number(b"time-pos", 1.);
        state.number(b"duration", 10.);
        assert!(state.progress().is_none());
        state.has_video = true;
        state.loaded = true;
        state.frames = 1;
        assert_eq!(state.progress().map(|s| s.position_seconds), Some(1.));
        state.seeking = true;
        assert!(state.progress().is_none());
    }
}
