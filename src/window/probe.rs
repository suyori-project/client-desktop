//! Observe the actual window backbuffer after both the video and overlay
//! draws. No framebuffer readback is used during ordinary playback.
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, ColorImage};
use serde::Serialize;

use crate::DesktopError;
use crate::app::PlaybackProgress;
use crate::video::{Player, State};

const ACCENT: Color32 = Color32::from_rgb(31, 202, 185);
const SEEK: f64 = 9.0;
const DEADLINE: Duration = Duration::from_secs(25);

#[derive(Debug, Serialize)]
pub(crate) struct Evidence {
    pub backend: &'static str,
    pub frames: u64,
    pub width: usize,
    pub height: usize,
    pub video_codec: String,
    pub pixel_format: String,
    pub subtitle_codec: String,
    pub moving_pixels: usize,
    pub styled_subtitle_pixels: usize,
    pub before_seek: f64,
    pub after_seek: f64,
    pub position_seconds: f64,
    pub duration_seconds: f64,
}

#[derive(Debug)]
enum Phase {
    Playing,
    Pausing,
    Hiding,
    Seeking,
    Resuming,
    Stopping,
}

pub(super) struct Probe {
    start: Instant,
    phase: Phase,
    previous: Option<std::sync::Arc<ColorImage>>,
    previous_time: f64,
    moving: usize,
    styled: usize,
    seek_count: u64,
    after_seek: f64,
    last: Option<PlaybackProgress>,
}

impl Probe {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
            phase: Phase::Playing,
            previous: None,
            previous_time: 0.,
            moving: 0,
            styled: 0,
            seek_count: 0,
            after_seek: 0.,
            last: None,
        }
    }

    pub fn check(
        &mut self,
        ui: &egui::Ui,
        player: &Player,
        backend: &'static str,
    ) -> Result<Option<Evidence>, DesktopError> {
        let ctx = ui.ctx();
        let state = &player.state;
        if state.ended || self.start.elapsed() > DEADLINE {
            return Err(DesktopError::Compositor(format!(
                "verification failed during {:?} ({} frames, {:.2}s, {} seeks, paused={}, subtitles={}, ASS={})",
                self.phase,
                state.frames,
                state.position.unwrap_or_default(),
                state.seeks,
                state.paused,
                state.subtitles,
                state.sub_codec == "ass",
            )));
        }
        if matches!(self.phase, Phase::Stopping) && state.stopped {
            return self.evidence(backend, state).map(Some);
        }

        // A UI-only mark in a fixed corner must be in the same image as
        // the moving frame. It stays outside all video comparison regions.
        let marker = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(32., 12.));
        ui.painter().rect_filled(marker, 0., ACCENT);
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        let Some(progress) = state.progress() else {
            return Ok(None);
        };
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        let Some(image) = image.filter(|im| has_overlay(im)) else {
            return Ok(None);
        };
        let t = progress.position_seconds;
        match self.phase {
            Phase::Playing if !progress.paused && (0.3..5.).contains(&t) => {
                if let Some(before) = &self.previous {
                    if t - self.previous_time > 0.25 && state.frames >= 4 {
                        self.moving = moving_pixels(before, &image);
                        if self.moving > 120 {
                            player.pause()?;
                            self.phase = Phase::Pausing;
                        }
                    }
                } else {
                    self.previous = Some(image);
                    self.previous_time = t;
                }
            }
            Phase::Pausing if progress.paused && state.subtitles && state.sub_codec == "ass" => {
                self.previous_time = t;
                self.previous = Some(image);
                player.toggle_subtitles()?;
                self.phase = Phase::Hiding;
            }
            Phase::Hiding if progress.paused && !state.subtitles => {
                if let Some(before) = &self.previous {
                    self.styled = removed_cue_pixels(before, &image);
                    if self.styled > 80 && (t - self.previous_time).abs() < 0.1 {
                        self.seek_count = state.seeks;
                        self.previous = Some(image);
                        player.toggle_subtitles()?;
                        player.seek(SEEK)?;
                        self.phase = Phase::Seeking;
                    }
                }
            }
            Phase::Seeking
                if progress.paused
                    && state.subtitles
                    && state.seeks > self.seek_count
                    && (t - SEEK).abs() < 0.25 =>
            {
                if self
                    .previous
                    .as_ref()
                    .is_some_and(|before| moving_pixels(before, &image) > 120)
                {
                    self.after_seek = t;
                    self.previous = Some(image);
                    player.pause()?;
                    self.phase = Phase::Resuming;
                }
            }
            Phase::Resuming
                if !progress.paused
                    && t - self.after_seek > 0.3
                    && self
                        .previous
                        .as_ref()
                        .is_some_and(|before| moving_pixels(before, &image) > 120) =>
            {
                self.last = Some(progress);
                player.stop()?;
                self.phase = Phase::Stopping;
            }
            _ => {}
        }
        Ok(None)
    }

    fn evidence(&self, backend: &'static str, state: &State) -> Result<Evidence, DesktopError> {
        let incomplete = || DesktopError::Compositor("incomplete playback verification".into());
        let image = self.previous.as_ref().ok_or_else(incomplete)?;
        let progress = self.last.ok_or_else(incomplete)?;
        if state.video_codec != "hevc"
            || !state.pixel_format.contains("10")
            || state.sub_codec != "ass"
        {
            return Err(DesktopError::Compositor(
                "expected HEVC Main 10 and ASS".into(),
            ));
        }
        Ok(Evidence {
            backend,
            frames: state.frames,
            width: image.width(),
            height: image.height(),
            video_codec: state.video_codec.clone(),
            pixel_format: state.pixel_format.clone(),
            subtitle_codec: state.sub_codec.clone(),
            moving_pixels: self.moving,
            styled_subtitle_pixels: self.styled,
            before_seek: self.previous_time,
            after_seek: self.after_seek,
            position_seconds: progress.position_seconds,
            duration_seconds: progress.duration_seconds,
        })
    }
}

fn has_overlay(image: &ColorImage) -> bool {
    image.width() > 240 && image.height() > 160 && image[(3, 3)] == ACCENT
}

// Ignore controls and both subtitle regions. Compare luminance changes in
// the center band, since a change of timestamp alone says nothing about GL.
fn moving_pixels(a: &ColorImage, b: &ColorImage) -> usize {
    if a.size != b.size {
        return 0;
    }
    let range = a.pixels.len() / 3..2 * a.pixels.len() / 3;
    a.pixels[range.clone()]
        .iter()
        .zip(&b.pixels[range])
        .filter(|(a, b)| a.g().abs_diff(b.g()) > 20)
        .count()
}

// The fixture positions a magenta ASS line in the top third. Count only
// pixels which lose that color when libass is hidden on the paused frame.
fn removed_cue_pixels(a: &ColorImage, b: &ColorImage) -> usize {
    if a.size != b.size {
        return 0;
    }
    let magenta = |c: Color32| c.r() > 190 && c.g() < 70 && c.b() > 190;
    a.pixels
        .iter()
        .zip(&b.pixels)
        .take(a.pixels.len() / 3)
        .filter(|(a, b)| magenta(**a) && !magenta(**b))
        .count()
}
