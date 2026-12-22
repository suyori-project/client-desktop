//! Test-only real GPUI screenshot capture harness (`#[cfg(all(test, target_os = "linux"))]`).
//!
//! Launches a genuine Wayland GPUI window using `ProbeWaylandRendererFactory` and captures
//! full-window rendered scenes at Desktop (`1440x900`) and Ultrawide (`2560x1080`) for
//! every primary surface, including live zero-copy `libmpv` video decoding on `probe.mkv`.

#![cfg(all(test, target_os = "linux"))]
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    App, AppContext as _, Bounds, Context, Point, Render, Window, WindowBounds, WindowOptions,
    prelude::*, px, size,
};

use super::capture_fixtures::populate_demo_state;
use super::nav_rail::NavDestination;
use super::root_view::{RootView, Route};
use crate::ui::Settings;
use crate::ui::icons::SuyoriAssets;
use crate::video::{ProbeRendererMetrics, ProbeWaylandRendererFactory, VideoSource};

#[derive(Clone, Copy)]
struct ShotSpec {
    name: &'static str,
    width: f32,
    height: f32,
    needs_video: bool,
}

const SHOTS: &[ShotSpec] = &[
    ShotSpec {
        name: "01-sign-in-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: false,
    },
    ShotSpec {
        name: "02-home-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: false,
    },
    ShotSpec {
        name: "03-calendar-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: false,
    },
    ShotSpec {
        name: "04-library-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: false,
    },
    ShotSpec {
        name: "05-title-details-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: false,
    },
    ShotSpec {
        name: "06-stream-selector-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: false,
    },
    ShotSpec {
        name: "07-player-hud-visible-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: true,
    },
    ShotSpec {
        name: "08-player-hud-hidden-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: true,
    },
    ShotSpec {
        name: "09-player-stats-1440x900",
        width: 1440.0,
        height: 900.0,
        needs_video: true,
    },
    ShotSpec {
        name: "01-sign-in-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: false,
    },
    ShotSpec {
        name: "02-home-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: false,
    },
    ShotSpec {
        name: "03-calendar-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: false,
    },
    ShotSpec {
        name: "04-library-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: false,
    },
    ShotSpec {
        name: "05-title-details-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: false,
    },
    ShotSpec {
        name: "06-stream-selector-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: false,
    },
    ShotSpec {
        name: "07-player-hud-visible-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: true,
    },
    ShotSpec {
        name: "08-player-hud-hidden-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: true,
    },
    ShotSpec {
        name: "09-player-stats-2560x1080",
        width: 2560.0,
        height: 1080.0,
        needs_video: true,
    },
];

struct CaptureDriver {
    root: gpui::Entity<RootView>,
    out_dir: PathBuf,
    probe_mkv: PathBuf,
    shot_idx: usize,
    settle_frames: usize,
    video_loaded: bool,
    done: bool,
    error: Rc<RefCell<Option<String>>>,
}

impl CaptureDriver {
    fn configure_shot(&mut self, spec: ShotSpec, window: &mut Window, cx: &mut Context<Self>) {
        window.resize(size(px(spec.width), px(spec.height)));
        let mkv = self.probe_mkv.clone();
        let should_load = spec.needs_video && !self.video_loaded;
        if should_load {
            self.video_loaded = true;
        }
        self.root.update(cx, |view, cx| {
            view.selector.open = false;
            view.settings_open = false;
            view.library.conflicts_drawer_open = false;
            view.player_state.stats_open = false;
            view.player_state.open_popover = None;
            view.player_state.hud_visible = true;

            if spec.name.starts_with("01-sign-in") {
                view.route = Route::Auth;
            } else if spec.name.starts_with("02-home") {
                view.route = Route::Browse(NavDestination::Home);
            } else if spec.name.starts_with("03-calendar") {
                view.route = Route::Browse(NavDestination::Calendar);
            } else if spec.name.starts_with("04-library") {
                view.route = Route::Browse(NavDestination::Library);
                view.library.conflicts_drawer_open = true;
            } else if spec.name.starts_with("05-title-details") {
                view.route = Route::TitleDetails("m-1".to_owned());
            } else if spec.name.starts_with("06-stream-selector") {
                view.route = Route::TitleDetails("m-1".to_owned());
                view.selector.open = true;
            } else if spec.name.starts_with("07-player-hud-visible") {
                view.route = Route::Player;
                view.player_state.hud_visible = true;
                view.player_state.stats_open = false;
            } else if spec.name.starts_with("08-player-hud-hidden") {
                view.route = Route::Player;
                view.player_state.hud_visible = false;
                view.player_state.stats_open = false;
            } else if spec.name.starts_with("09-player-stats") {
                view.route = Route::Player;
                view.player_state.hud_visible = true;
                view.player_state.stats_open = true;
            }

            if should_load {
                let _ = view.video_player.borrow_mut().load(VideoSource::Local(mkv));
            }
            cx.notify();
        });
    }

    fn step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.done {
            return;
        }
        if self.shot_idx >= SHOTS.len() {
            self.done = true;
            self.root
                .update(cx, |v, _| v.video_player.borrow_mut().shutdown());
            window.remove_window();
            cx.quit();
            return;
        }
        let spec = SHOTS[self.shot_idx];
        if self.settle_frames == 0 {
            self.configure_shot(spec, window, cx);
            self.settle_frames = 1;
            cx.notify();
            return;
        }

        let win_sz = window.bounds().size;
        let size_matches = (f32::from(win_sz.width) - spec.width).abs() < 2.0
            && (f32::from(win_sz.height) - spec.height).abs() < 2.0;
        if !size_matches && self.settle_frames < 40 {
            self.settle_frames += 1;
            cx.notify();
            return;
        }
        if spec.needs_video {
            let ready = self.root.update(cx, |v, _| {
                let mut vp = v.video_player.borrow_mut();
                let _ = vp.poll();
                vp.state.frames >= 4 && vp.state.position.unwrap_or(0.0) >= 0.3
            });
            if !ready && self.settle_frames < 120 {
                self.settle_frames += 1;
                cx.notify();
                return;
            }
        } else if self.settle_frames < 4 {
            self.settle_frames += 1;
            cx.notify();
            return;
        }

        match window.render_to_image() {
            Ok(img) => {
                let path = self.out_dir.join(format!("{}.png", spec.name));
                if let Err(err) = img.save(&path) {
                    *self.error.borrow_mut() = Some(format!("save {}: {err}", path.display()));
                    self.done = true;
                    window.remove_window();
                    cx.quit();
                    return;
                }
                eprintln!(
                    "Captured {} ({}x{})",
                    path.display(),
                    img.width(),
                    img.height()
                );
            }
            Err(err) => {
                *self.error.borrow_mut() = Some(format!("render {}: {err:#}", spec.name));
                self.done = true;
                window.remove_window();
                cx.quit();
                return;
            }
        }

        self.shot_idx += 1;
        self.settle_frames = 0;
        cx.notify();
    }
}

impl Render for CaptureDriver {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        window.on_next_frame(move |window, cx| {
            if let Some(ent) = weak.upgrade() {
                ent.update(cx, |driver, cx| driver.step(window, cx));
            }
        });
        gpui::div().size_full().child(self.root.clone())
    }
}

#[test]
#[ignore = "requires headless Wayland compositor (labwc) and target/probe.mkv"]
fn capture_gpui_screenshots() {
    let out_dir = PathBuf::from(
        std::env::var("SUYORI_SCREENSHOT_DIR").unwrap_or_else(|_| "target/screenshots".to_owned()),
    );
    let probe_mkv = PathBuf::from(
        std::env::var("SUYORI_PROBE_MKV").unwrap_or_else(|_| "target/probe.mkv".to_owned()),
    );
    assert!(probe_mkv.is_file(), "missing {}", probe_mkv.display());
    std::fs::create_dir_all(&out_dir).expect("create screenshot dir");

    let metrics = ProbeRendererMetrics::default();
    let factory = gpui_platform::DynRendererFactory(Rc::new(ProbeWaylandRendererFactory::new(
        metrics.clone(),
    )));
    let error: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let err_slot = error.clone();
    let out_dir_run = out_dir.clone();

    gpui::application()
        .with_assets(SuyoriAssets)
        .run(move |cx: &mut App| {
            let bounds = Bounds::new(Point::default(), size(px(1440.0), px(900.0)));
            let mut options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            options.renderer_factory = Some(factory.clone());
            let metrics_inner = metrics.clone();
            let opened = cx.open_window(options, move |_, cx| {
                let settings = Settings {
                    server_url: String::new(),
                    client_id: "suyori-desktop-capture".to_owned(),
                    ca_file: None,
                    queue_file: None,
                };
                let root = cx.new(|cx| {
                    let mut view = RootView::new(settings, cx).expect("RootView::new");
                    view.video_player
                        .borrow_mut()
                        .set_probe_metrics(metrics_inner.clone());
                    populate_demo_state(&mut view);
                    view
                });
                cx.new(|_| CaptureDriver {
                    root,
                    out_dir: out_dir_run,
                    probe_mkv,
                    shot_idx: 0,
                    settle_frames: 0,
                    video_loaded: false,
                    done: false,
                    error: err_slot,
                })
            });
            assert!(opened.is_ok(), "failed to open GPUI capture window");
            cx.activate(true);
        });

    if let Some(msg) = error.borrow_mut().take() {
        panic!("screenshot capture failed: {msg}");
    }
    for spec in SHOTS {
        let path = out_dir.join(format!("{}.png", spec.name));
        let meta = std::fs::metadata(&path).expect("screenshot exists");
        assert!(
            meta.len() > 2_000,
            "screenshot {} too small",
            path.display()
        );
    }
}
