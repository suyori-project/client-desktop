//! Verification-only GPUI window runner for `--probe-compositor` and `verify_stream`.
//!
//! Opens a real Wayland or Windows GPUI window, composites zero-copy `libmpv` video
//! beneath opaque + semi-transparent GPUI HUD overlays, verifies moving pixels,
//! alpha blending, styled ASS subtitle toggle delta, live GPU target resize, exact seek,
//! resume, and clean shutdown.

#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, IntoElement, Point, Render, Window, WindowBounds,
    WindowOptions, div, gpu_canvas, prelude::*, px, rgb, rgba, size,
};

use super::icons::SuyoriAssets;
use crate::DesktopError;
use crate::video::{
    Evidence, INITIAL_SIZE, Probe, ProbeAction, RESIZED_SIZE, VideoPlayer, VideoSource,
};
#[cfg(target_os = "linux")]
use crate::video::{ProbeRendererMetrics, ProbeWaylandRendererFactory};

const ACCENT_HEX: u32 = 0x1f_ca_b9;
const ALPHA_HUD_RGBA: u32 = 0x1f_ca_b9_80;
const HUD_SCRIM_RGBA: u32 = 0x0b_0e_14_b8;
const CANVAS_BG_HEX: u32 = 0x09_09_0b;

type SharedOutcome = Rc<RefCell<Option<Result<Evidence, DesktopError>>>>;

struct ProbeView {
    player: Rc<RefCell<VideoPlayer>>,
    video_size: [u32; 2],
    probe: Probe,
    backend: &'static str,
    outcome: SharedOutcome,
    #[cfg(target_os = "linux")]
    metrics: ProbeRendererMetrics,
    #[cfg(target_os = "windows")]
    presented_frames: u64,
    finished: bool,
    paint_error: Rc<RefCell<Option<DesktopError>>>,
}

impl ProbeView {
    fn finish(
        &mut self,
        result: Result<Evidence, DesktopError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.player.borrow_mut().shutdown();
        if !self.finished {
            self.finished = true;
            *self.outcome.borrow_mut() = Some(result);
        }
        window.remove_window();
        cx.quit();
    }

    fn step_probe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paint_err = self.paint_error.borrow_mut().take();
        if let Some(err) = paint_err {
            self.finish(Err(err), window, cx);
            return;
        }
        if self.finished {
            return;
        }
        let poll_res = self.player.borrow_mut().poll();
        if let Err(err) = poll_res {
            self.finish(Err(err), window, cx);
            return;
        }
        #[cfg(target_os = "windows")]
        {
            self.presented_frames += 1;
        }

        // Only probe mode reads back the composited scene via `Window::render_to_image()`.
        let image = match window.render_to_image() {
            Ok(img) => img,
            Err(err) => {
                self.finish(
                    Err(DesktopError::Compositor(format!(
                        "compositor frame capture failed: {err:#}"
                    ))),
                    window,
                    cx,
                );
                return;
            }
        };

        let action = {
            let mut player = self.player.borrow_mut();
            self.probe.step(&mut player, image)
        };
        match action {
            Ok(ProbeAction::Continue) => {}
            Ok(ProbeAction::ResizeViewport) => {
                // Resize the GPU video canvas in-place to verify live ring reallocation
                // without racing async Wayland `xdg_toplevel::configure` window resizes.
                self.video_size = RESIZED_SIZE;
                cx.notify();
            }
            Ok(ProbeAction::Done) => {
                #[cfg(target_os = "linux")]
                let presented = self.metrics.presented_frames();
                #[cfg(target_os = "windows")]
                let presented = self.presented_frames;
                let old_probe = std::mem::replace(&mut self.probe, Probe::new());
                let player = self.player.borrow();
                let res = old_probe.into_evidence(self.backend, presented, &player);
                drop(player);
                self.finish(res, window, cx);
            }
            Err(err) => self.finish(Err(err), window, cx),
        }
    }
}

impl Render for ProbeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player_handle = self.player.clone();
        let paint_error = self.paint_error.clone();
        let [vid_w, vid_h] = self.video_size;
        let transport_label = self.player.borrow().transport();

        let view_entity = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            if let Some(entity) = view_entity.upgrade() {
                entity.update(cx, |view, cx| {
                    view.step_probe(window, cx);
                    cx.notify();
                });
            }
        });

        let video_layer = gpu_canvas(move |gpu| {
            let mut player = player_handle.borrow_mut();
            if let Err(err) = player.paint(gpu) {
                let mut slot = paint_error.borrow_mut();
                if slot.is_none() {
                    *slot = Some(err);
                }
            }
        })
        .w(px(vid_w as f32))
        .h(px(vid_h as f32));

        let bounds = window.bounds().size;
        let ox = f32::from(bounds.width) * 0.60;
        let oy = f32::from(bounds.height) * 0.42;
        let ow = (f32::from(bounds.width) * 0.18).max(40.0);
        let oh = (f32::from(bounds.height) * 0.14).max(24.0);

        div()
            .size_full()
            .relative()
            .bg(rgb(CANVAS_BG_HEX))
            .child(video_layer)
            .child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .left(px(0.0))
                    .w(px(32.0))
                    .h(px(12.0))
                    .bg(rgb(ACCENT_HEX)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(ox))
                    .top(px(oy))
                    .w(px(ow))
                    .h(px(oh))
                    .bg(rgba(ALPHA_HUD_RGBA)),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(16.0))
                    .left(px(16.0))
                    .right(px(16.0))
                    .px(px(14.0))
                    .py(px(10.0))
                    .rounded(px(10.0))
                    .bg(rgba(HUD_SCRIM_RGBA))
                    .text_color(rgb(0xf4_f4_f6))
                    .flex()
                    .justify_between()
                    .child("Suyori Desktop")
                    .child(transport_label),
            )
    }
}

/// Run the real zero-copy GPUI + `libmpv` compositor verification probe on `source`.
pub(crate) fn run_compositor_probe(
    source: VideoSource,
    ca_file: Option<&std::path::Path>,
) -> Result<Evidence, DesktopError> {
    let player = VideoPlayer::new(Some(source))?;
    if let Some(ca) = ca_file {
        player.trust_ca(ca)?;
    }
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

    gpui::application()
        .with_assets(SuyoriAssets)
        .run(move |cx: &mut App| {
            let bounds = Bounds::new(
                Point::default(),
                size(px(INITIAL_SIZE[0] as f32), px(INITIAL_SIZE[1] as f32)),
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
                    player.set_probe_metrics(metrics_for_view.clone());
                    ProbeView {
                        player: Rc::new(RefCell::new(player)),
                        video_size: INITIAL_SIZE,
                        probe: Probe::new(),
                        backend,
                        outcome: writer_open,
                        #[cfg(target_os = "linux")]
                        metrics: metrics_for_view,
                        #[cfg(target_os = "windows")]
                        presented_frames: 0,
                        finished: false,
                        paint_error: Rc::new(RefCell::new(None)),
                    }
                })
            });
            if let Err(err) = opened {
                *writer.borrow_mut() = Some(Err(DesktopError::Compositor(format!(
                    "failed to open GPUI window: {err:#}"
                ))));
                cx.quit();
                return;
            }
            cx.activate(true);
        });

    outcome
        .borrow_mut()
        .take()
        .ok_or_else(|| DesktopError::Compositor("window closed before verification".into()))?
}
