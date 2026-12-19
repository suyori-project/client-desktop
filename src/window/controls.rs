//! In-scene playback controls. The video and every control share one window.
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use super::style::{self, TEXT};
use crate::DesktopError;
use crate::app::{ActivePlaybackSession, PlaybackProgress};
use crate::video::Player;
use eframe::egui::{self, Key, RichText};

pub(super) struct Playback {
    session: Box<ActivePlaybackSession>,
    last_interaction: Instant,
    last_report: Instant,
    last_paused: bool,
    started: Instant,
    full_screen: bool,
    scrubbing: Option<f64>,
}

pub(super) enum Action {
    Continue,
    Report(PlaybackProgress),
    Finish,
}

impl Playback {
    pub fn new(session: Box<ActivePlaybackSession>) -> Self {
        Self {
            session,
            last_interaction: Instant::now(),
            last_report: Instant::now(),
            last_paused: false,
            started: Instant::now(),
            full_screen: false,
            scrubbing: None,
        }
    }

    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        frame: &mut eframe::Frame,
        player: &mut Player,
        title: &str,
    ) -> Result<Action, DesktopError> {
        ctx.request_repaint_after(Duration::from_millis(10));
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(egui::Color32::BLACK))
            .show(ctx, |ui| player.paint(ui, frame, ui.max_rect()))
            .inner?;
        let state = &player.state;
        if state.ended {
            return Ok(Action::Finish);
        }
        if state.loaded && !state.has_video && self.started.elapsed() > Duration::from_secs(8)
            || state.frames == 0 && self.started.elapsed() > Duration::from_secs(30)
        {
            return Err(DesktopError::Mpv("no video output".into()));
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if ctx.input(|i| {
            i.pointer.delta().length_sq() > 0. || i.pointer.any_down() || !i.keys_down.is_empty()
        }) {
            self.last_interaction = Instant::now();
        }
        if pressed(Key::Escape) {
            if self.full_screen {
                self.toggle_fullscreen(ctx);
            } else {
                return Ok(Action::Finish);
            }
        }
        if pressed(Key::F) {
            self.toggle_fullscreen(ctx);
        }
        if pressed(Key::Space) && state.loaded {
            player.pause()?;
        }
        if pressed(Key::C) {
            player.toggle_subtitles()?;
        }
        if let Some(pos) = state.position {
            if pressed(Key::ArrowLeft) {
                player.seek((pos - 10.).max(0.))?;
            }
            if pressed(Key::ArrowRight) {
                player.seek((pos + 10.).min(state.duration.unwrap_or(f64::MAX)))?;
            }
        }
        let visible = self.last_interaction.elapsed() < Duration::from_secs(3)
            || state.paused
            || state.frames == 0
            || self.scrubbing.is_some();
        if visible {
            let quit = egui::Area::new("heading".into())
                .anchor(egui::Align2::LEFT_TOP, [16., 16.])
                .show(ctx, |ui| {
                    overlay()
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let quit = ui.button("Back").clicked();
                                ui.add(
                                    egui::Label::new(RichText::new(title).color(TEXT)).truncate(),
                                );
                                quit
                            })
                            .inner
                        })
                        .inner
                })
                .inner;
            if quit {
                return Ok(Action::Finish);
            }
            egui::Area::new("transport".into())
                .anchor(egui::Align2::CENTER_BOTTOM, [0., -18.])
                .show(ctx, |ui| {
                    overlay()
                        .show(ui, |ui| {
                            ui.set_width((ctx.content_rect().width() - 78.).min(920.));
                            self.transport(ui, player)
                        })
                        .inner
                })
                .inner?;
        }
        if let Some(trigger) = state
            .position
            .and_then(|p| self.session.active_skip_segment(p))
        {
            let skip = egui::Area::new("skip".into())
                .anchor(egui::Align2::RIGHT_BOTTOM, [-20., -142.])
                .show(ctx, |ui| ui.add(style::primary(&trigger.label)).clicked())
                .inner;
            if skip {
                player.seek(trigger.end_seconds)?;
            }
        }
        if let Some(sample) = state.progress()
            && (self.last_paused != sample.paused
                || !sample.paused && self.last_report.elapsed() > Duration::from_secs(10))
        {
            self.last_report = Instant::now();
            self.last_paused = sample.paused;
            return Ok(Action::Report(sample));
        }
        Ok(Action::Continue)
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.full_screen = !self.full_screen;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.full_screen));
    }

    fn transport(&mut self, ui: &mut egui::Ui, player: &Player) -> Result<(), DesktopError> {
        let state = &player.state;
        if state.frames == 0 {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Opening video…");
            });
            return Ok(());
        }
        if let (Some(pos), Some(end)) = (state.position, state.duration) {
            let mut time = self.scrubbing.unwrap_or(pos);
            ui.spacing_mut().slider_width = ui.available_width();
            let slider = ui.add(egui::Slider::new(&mut time, 0.0..=end).show_value(false));
            if slider.dragged() {
                self.scrubbing = Some(time);
            } else if slider.drag_stopped() || slider.changed() {
                player.seek(self.scrubbing.take().unwrap_or(time))?;
            }
        }
        ui.horizontal_wrapped(|ui| -> Result<(), DesktopError> {
            if ui
                .button(if state.paused { "Play" } else { "Pause" })
                .clicked()
            {
                player.pause()?;
            }
            ui.label(format!(
                "{} / {}",
                clock(self.scrubbing.or(state.position)),
                clock(state.duration)
            ));
            if let Some(level) = state.volume {
                let mut level = level as u8;
                ui.spacing_mut().slider_width = 76.;
                if ui
                    .add(egui::Slider::new(&mut level, 0..=100).show_value(false))
                    .on_hover_text("Volume")
                    .changed()
                {
                    player.volume(level)?;
                }
            }
            if ui
                .selectable_label(state.subtitles, "CC")
                .on_hover_text("Toggle subtitles (C)")
                .clicked()
            {
                player.toggle_subtitles()?;
            }
            if ui
                .button(if self.full_screen {
                    "Window"
                } else {
                    "Full screen"
                })
                .clicked()
            {
                self.toggle_fullscreen(ui.ctx());
            }
            Ok(())
        })
        .inner
    }
}

fn overlay() -> egui::Frame {
    egui::Frame::new()
        .fill(egui::Color32::from_black_alpha(195))
        .corner_radius(12)
        .inner_margin(10)
}

fn clock(seconds: Option<f64>) -> String {
    let Some(s) = seconds.map(|s| s as u64) else {
        return "--:--".into();
    };
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
