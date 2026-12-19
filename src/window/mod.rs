//! Native window lifecycle.
#![forbid(unsafe_code)]

mod application;
mod connection;
mod controls;
mod library;
mod probe;
mod progress;
mod style;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use eframe::egui;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::DesktopError;
use crate::app::{ActivePlaybackSession, PlaybackProgress};
use crate::video::Player;
use probe::{Evidence, Probe};

fn backend(cc: &eframe::CreationContext<'_>) -> Result<&'static str, DesktopError> {
    let window = cc
        .window_handle()
        .map_err(|_| DesktopError::Compositor("no native window".into()))?;
    match window.as_raw() {
        RawWindowHandle::Wayland(_) => Ok("wayland"),
        RawWindowHandle::Win32(_) => Ok("windows"),
        _ => Err(DesktopError::Compositor(
            "requires Wayland or Windows".into(),
        )),
    }
}

type Outcome = Rc<RefCell<Option<Result<Evidence, DesktopError>>>>;

struct Verification {
    backend: &'static str,
    player: Option<Player>,
    probe: Probe,
    outcome: Outcome,
}

impl eframe::App for Verification {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let Some(player) = &mut self.player else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(10));
        let result = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                player.paint(ui, frame, ui.max_rect())?;
                self.probe.check(ui, player, self.backend)
            })
            .inner;
        if let Some(result) = result.transpose() {
            *self.outcome.borrow_mut() = Some(result);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.player.take();
    }
}

pub(crate) fn options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([960., 540.])
            .with_min_inner_size([540., 340.]),
        ..Default::default()
    }
}

/// Decode the native playback fixture in a window and measure rendered pixels,
/// seeking and session teardown. Only successful verification returns evidence.
pub fn verify_compositor(path: &Path) -> Result<serde_json::Value, DesktopError> {
    let evidence = measure(|player| player.local(path))?;
    Ok(serde_json::json!({
        "seamless_scene_graph_verified": true,
        "playback": evidence,
    }))
}

/// Verify a resolved HEVC + ASS fixture with the same secure loading path used
/// by the interactive player. Returns the last observed sample for reporting.
/// The caller owns the server session and must stop it even on failure.
pub fn verify_stream(
    session: &ActivePlaybackSession,
    ca: Option<&Path>,
) -> Result<PlaybackProgress, DesktopError> {
    let stream = session
        .resolved
        .primary_stream
        .as_option()
        .ok_or_else(|| DesktopError::InvalidState("missing primary stream".into()))?;
    let evidence = measure(|player| {
        if let Some(path) = ca {
            player.trust_ca(path)?;
        }
        player.stream(stream)
    })?;
    Ok(PlaybackProgress {
        position_seconds: evidence.position_seconds,
        duration_seconds: evidence.duration_seconds,
        paused: true,
    })
}

fn measure(
    load: impl FnOnce(&mut Player) -> Result<(), DesktopError>,
) -> Result<Evidence, DesktopError> {
    let outcome = Rc::new(RefCell::new(None));
    let writer = outcome.clone();
    eframe::run_native(
        "Suyori",
        options(),
        Box::new(move |cc| {
            let backend = backend(cc)?;
            let mut player = Player::new(cc)?;
            load(&mut player)?;
            Ok(Box::new(Verification {
                backend,
                player: Some(player),
                probe: Probe::new(),
                outcome: writer,
            }))
        }),
    )
    .map_err(|err| DesktopError::Compositor(err.to_string()))?;
    outcome
        .take()
        .ok_or_else(|| DesktopError::Compositor("window closed before verification".into()))?
}

/// User-selected Public API, trust roots, and queue location.
#[derive(Clone)]
pub struct Settings {
    /// HTTPS Public API base URL.
    pub server_url: String,
    /// Identifier advertised during stream selection.
    pub client_id: String,
    /// Optional trusted CA bundle in PEM format.
    pub ca_file: Option<std::path::PathBuf>,
    /// Optional per-user file for pending offline progress.
    pub queue_file: Option<std::path::PathBuf>,
}

/// Run the desktop application on the main thread until the user closes it.
pub fn run(settings: Settings) -> Result<(), DesktopError> {
    eframe::run_native(
        "Suyori",
        options(),
        Box::new(move |cc| Ok(Box::new(application::Application::new(cc, settings)?))),
    )
    .map_err(|err| DesktopError::Compositor(err.to_string()))
}
