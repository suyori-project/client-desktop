//! Native GPUI scene compositing zero-copy `libmpv` video beneath alpha-blended UI overlays.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, IntoElement, KeyDownEvent, Render, Window, WindowBounds,
    WindowOptions, div, gpu_canvas, prelude::*, px, rgb, rgba, size,
};

use crate::PrototypeError;
use crate::player::VideoPlayer;
use crate::probe::{Evidence, INITIAL_SIZE, Probe, ProbeAction, RESIZED_SIZE};

#[cfg(target_os = "linux")]
use crate::probe_renderer::{ProbeRendererMetrics, ProbeWaylandRendererFactory};

const ACCENT_HEX: u32 = 0x1f_ca_b9;
const ALPHA_HUD_RGBA: u32 = 0x1f_ca_b9_80;
const HUD_SCRIM_RGBA: u32 = 0x0b_0e_14_b8;
const CANVAS_BG_HEX: u32 = 0x09_0b_0f;

type SharedOutcome = Rc<RefCell<Option<Result<Evidence, PrototypeError>>>>;

/// GPUI view hosting the zero-copy `gpu_canvas` video layer and alpha-blended UI overlays.
struct PlayerView {
    player: Rc<RefCell<VideoPlayer>>,
    video_size: [u32; 2],
    show_hud: bool,
    probe: Option<ProbeContext>,
    paint_error: Rc<RefCell<Option<PrototypeError>>>,
}

struct ProbeContext {
    probe: Probe,
    backend: &'static str,
    outcome: SharedOutcome,
    #[cfg(target_os = "linux")]
    metrics: ProbeRendererMetrics,
    #[cfg(target_os = "windows")]
    presented_frames: u64,
    finished: bool,
}

impl PlayerView {
    fn new(player: VideoPlayer, probe: Option<ProbeContext>) -> Self {
        Self {
            player: Rc::new(RefCell::new(player)),
            video_size: INITIAL_SIZE,
            show_hud: true,
            probe,
            paint_error: Rc::new(RefCell::new(None)),
        }
    }

    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.probe.is_some() {
            return;
        }
        let key = event.keystroke.key.as_str();
        let player = self.player.borrow();
        let _ = match key {
            "space" => player.toggle_pause(),
            "left" => player.seek_relative(-10.0),
            "right" => player.seek_relative(10.0),
            "c" => player.toggle_subtitles(),
            "h" => {
                self.show_hud = !self.show_hud;
                cx.notify();
                Ok(())
            }
            "escape" | "q" => {
                drop(player);
                self.player.borrow_mut().shutdown();
                window.remove_window();
                cx.quit();
                return;
            }
            _ => Ok(()),
        };
    }

    fn finish_probe(
        &mut self,
        result: Result<Evidence, PrototypeError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.player.borrow_mut().shutdown();
        if let Some(probe_ctx) = &mut self.probe
            && !probe_ctx.finished
        {
            probe_ctx.finished = true;
            *probe_ctx.outcome.borrow_mut() = Some(result);
        }
        window.remove_window();
        cx.quit();
    }

    fn step_probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pending_err = self.paint_error.borrow_mut().take();
        if let Some(err) = pending_err {
            self.finish_probe(Err(err), window, cx);
            return;
        }
        if self.probe.as_ref().is_none_or(|p| p.finished) {
            return;
        }

        let poll_res = self.player.borrow_mut().poll();
        if let Err(err) = poll_res {
            self.finish_probe(Err(err), window, cx);
            return;
        }

        #[cfg(target_os = "windows")]
        if let Some(probe_ctx) = &mut self.probe {
            probe_ctx.presented_frames += 1;
        }

        // Only probe mode reads back the composited scene via `Window::render_to_image()`.
        // Ordinary live playback never performs any framebuffer readback.
        let image = match window.render_to_image() {
            Ok(img) => img,
            Err(err) => {
                self.finish_probe(
                    Err(PrototypeError::Compositor(format!(
                        "compositor frame capture failed: {err:#}"
                    ))),
                    window,
                    cx,
                );
                return;
            }
        };

        let action = {
            let Some(probe_ctx) = &mut self.probe else {
                return;
            };
            let player = self.player.borrow();
            probe_ctx.probe.step(&player, image)
        };
        match action {
            Ok(ProbeAction::Continue) => {}
            Ok(ProbeAction::ResizeViewport) => {
                self.video_size = RESIZED_SIZE;
                window.resize(size(px(RESIZED_SIZE[0] as f32), px(RESIZED_SIZE[1] as f32)));
                cx.notify();
            }
            Ok(ProbeAction::Done) => {
                let result = {
                    let Some(probe_ctx) = &mut self.probe else {
                        return;
                    };
                    #[cfg(target_os = "linux")]
                    let presented = probe_ctx.metrics.presented_frames();
                    #[cfg(target_os = "windows")]
                    let presented = probe_ctx.presented_frames;
                    let backend = probe_ctx.backend;
                    let old_probe = std::mem::replace(&mut probe_ctx.probe, Probe::new());
                    let player = self.player.borrow();
                    old_probe.into_evidence(backend, presented, &player)
                };
                self.finish_probe(result, window, cx);
            }
            Err(err) => self.finish_probe(Err(err), window, cx),
        }
    }
}

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player_handle = self.player.clone();
        let paint_error = self.paint_error.clone();
        let is_probe = self.probe.is_some();
        let [vid_w, vid_h] = self.video_size;
        let show_hud = self.show_hud;

        let (paused, transport_label) = {
            let p = self.player.borrow();
            (p.state.paused, p.transport())
        };

        // Schedule continuous frame pacing while playing, and run probe checks right after render.
        let view_entity = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            if let Some(entity) = view_entity.upgrade() {
                entity.update(cx, |view, cx| {
                    if view.probe.is_some() {
                        view.step_probe(window, cx);
                    }
                    cx.notify();
                });
            }
        });

        let video_canvas = gpu_canvas(move |gpu| {
            let mut player = player_handle.borrow_mut();
            if let Err(err) = player.paint(gpu) {
                let mut slot = paint_error.borrow_mut();
                if slot.is_none() {
                    *slot = Some(err);
                }
            }
        });

        let video_layer = if is_probe {
            video_canvas.w(px(vid_w as f32)).h(px(vid_h as f32))
        } else {
            video_canvas.size_full()
        };

        let mut root = div()
            .size_full()
            .relative()
            .bg(rgb(CANVAS_BG_HEX))
            .on_key_down(cx.listener(Self::handle_key))
            .child(video_layer);

        if is_probe {
            // 1. Opaque top-left GPUI marker proving GPUI UI + video compose in one pass.
            root = root.child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .w(px(32.0))
                    .h(px(12.0))
                    .bg(rgb(ACCENT_HEX)),
            );

            // 2. Semi-transparent GPUI HUD patch positioned directly over live moving video
            //    to prove genuine GPU alpha-blending (moving pixels remain visible through tint).
            let bounds = window.bounds().size;
            let ox = f32::from(bounds.width) * 0.60;
            let oy = f32::from(bounds.height) * 0.42;
            let ow = (f32::from(bounds.width) * 0.18).max(40.0);
            let oh = (f32::from(bounds.height) * 0.14).max(24.0);
            root = root.child(
                div()
                    .absolute()
                    .left(px(ox))
                    .top(px(oy))
                    .w(px(ow))
                    .h(px(oh))
                    .bg(rgba(ALPHA_HUD_RGBA)),
            );
        }

        if show_hud {
            let status = if paused { "Paused" } else { "Playing" };
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left(px(16.0))
                    .right(px(16.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(10.0))
                    .bg(rgba(HUD_SCRIM_RGBA))
                    .text_color(rgb(0xf4_f6_fa))
                    .flex()
                    .justify_between()
                    .child(format!("Suyori GPUI Prototype · {status}"))
                    .child(format!("Zero-Copy: {transport_label}")),
            );
        }

        root
    }
}

/// Run the interactive GPUI + `libmpv` zero-copy player on a local media file.
pub fn run_player(source: PathBuf) -> Result<(), PrototypeError> {
    let player = VideoPlayer::new(source)?;
    let startup_err: Rc<RefCell<Option<PrototypeError>>> = Rc::new(RefCell::new(None));
    let err_slot = startup_err.clone();

    gpui::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(
            None,
            size(px(INITIAL_SIZE[0] as f32), px(INITIAL_SIZE[1] as f32)),
            cx,
        );
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |_, cx| cx.new(|_| PlayerView::new(player, None)),
        );
        if let Err(err) = opened {
            *err_slot.borrow_mut() = Some(PrototypeError::Compositor(err.to_string()));
            cx.quit();
            return;
        }
        cx.activate(true);
    });

    if let Some(err) = startup_err.borrow_mut().take() {
        return Err(err);
    }
    Ok(())
}

/// Run the real zero-copy GPUI + `libmpv` compositor verification probe on `source`.
///
/// Opens a real Wayland or Windows GPUI window, renders `source` with `vo=libmpv`
/// and zero per-frame CPU readbacks, verifies GPUI alpha-blended overlays, moving
/// video frames, styled ASS subtitle toggling, viewport/GPU-target resize, exact seek,
/// resume, and clean shutdown.
pub fn verify_compositor(source: PathBuf) -> Result<serde_json::Value, PrototypeError> {
    let player = VideoPlayer::new(source)?;
    let outcome: SharedOutcome = Rc::new(RefCell::new(None));
    let writer = outcome.clone();

    #[cfg(target_os = "linux")]
    let (backend, metrics) = ("wayland", ProbeRendererMetrics::default());
    #[cfg(target_os = "windows")]
    let backend = "windows";

    #[cfg(target_os = "linux")]
    let factory = gpui_platform::DynRendererFactory(Rc::new(ProbeWaylandRendererFactory::new(
        metrics.clone(),
    )));
    #[cfg(target_os = "linux")]
    let metrics_for_view = metrics.clone();

    gpui::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(
            None,
            size(px(INITIAL_SIZE[0] as f32), px(INITIAL_SIZE[1] as f32)),
            cx,
        );
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        #[cfg(target_os = "linux")]
        {
            options.renderer_factory = Some(factory.clone());
        }

        let writer_open = writer.clone();
        let opened = cx.open_window(options, move |_, cx| {
            cx.new(|_| {
                #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
                let mut player = player;
                #[cfg(target_os = "linux")]
                player.set_wl_display(metrics_for_view.wl_display());

                let probe_ctx = ProbeContext {
                    probe: Probe::new(),
                    backend,
                    outcome: writer_open,
                    #[cfg(target_os = "linux")]
                    metrics: metrics_for_view,
                    #[cfg(target_os = "windows")]
                    presented_frames: 0,
                    finished: false,
                };
                PlayerView::new(player, Some(probe_ctx))
            })
        });
        if let Err(err) = opened {
            *writer.borrow_mut() = Some(Err(PrototypeError::Compositor(format!(
                "failed to open GPUI window: {err:#}"
            ))));
            cx.quit();
            return;
        }
        cx.activate(true);
    });

    let evidence = outcome
        .borrow_mut()
        .take()
        .ok_or_else(|| PrototypeError::Compositor("window closed before verification".into()))??;

    Ok(serde_json::json!({
        "seamless_scene_graph_verified": true,
        "playback": evidence,
    }))
}
