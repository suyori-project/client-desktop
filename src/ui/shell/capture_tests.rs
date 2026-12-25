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

use suyori_contracts::buffa::EnumValue;
use suyori_contracts::suyori::api::v1::StreamSelectionMode;

use super::capture_fixtures::populate_demo_state;
use super::nav_rail::NavDestination;
use super::root_view::{RootView, Route};
use crate::ui::Settings;
use crate::ui::icons::SuyoriAssets;
use crate::ui::player::cinema_player::{NextEpisodeInfo, PlaybackEofState};
use crate::ui::player::popovers::PlayerPopover;
use crate::ui::stability::ScrollRouteKey;
use crate::ui::views::calendar_view::CalendarMode;
use crate::ui::views::detail::title_details::DetailPopover;
use crate::video::{ProbeRendererMetrics, ProbeWaylandRendererFactory, VideoSource};

#[derive(Clone, Copy)]
struct ShotSpec {
    name: &'static str,
    width: f32,
    height: f32,
    needs_video: bool,
}

const fn shot(name: &'static str, width: f32, height: f32, needs_video: bool) -> ShotSpec {
    ShotSpec {
        name,
        width,
        height,
        needs_video,
    }
}

const SHOTS: &[ShotSpec] = &[
    shot("01-sign-in-1440x900", 1440.0, 900.0, false),
    shot("02-home-1440x900", 1440.0, 900.0, false),
    shot("02b-discover-1440x900", 1440.0, 900.0, false),
    shot("03-calendar-1440x900", 1440.0, 900.0, false),
    shot("03b-calendar-month-1440x900", 1440.0, 900.0, false),
    shot("04-library-1440x900", 1440.0, 900.0, false),
    shot("04b-library-conflicts-1440x900", 1440.0, 900.0, false),
    shot("05-title-details-autoplay-1440x900", 1440.0, 900.0, false),
    shot(
        "05a-title-details-always-choose-1440x900",
        1440.0,
        900.0,
        false,
    ),
    shot("05b-title-details-popover-1440x900", 1440.0, 900.0, false),
    shot("06-stream-selector-1440x900", 1440.0, 900.0, false),
    shot("07-player-hud-visible-1440x900", 1440.0, 900.0, true),
    shot("07b-player-settings-1440x900", 1440.0, 900.0, true),
    shot("07c-player-tracks-1440x900", 1440.0, 900.0, true),
    shot("08-player-hud-hidden-1440x900", 1440.0, 900.0, true),
    shot("09-player-stats-1440x900", 1440.0, 900.0, true),
    shot("01-sign-in-2560x1080", 2560.0, 1080.0, false),
    shot("02-home-2560x1080", 2560.0, 1080.0, false),
    shot("02b-discover-2560x1080", 2560.0, 1080.0, false),
    shot("03-calendar-2560x1080", 2560.0, 1080.0, false),
    shot("04-library-2560x1080", 2560.0, 1080.0, false),
    shot("05-title-details-autoplay-2560x1080", 2560.0, 1080.0, false),
    shot(
        "05a-title-details-always-choose-2560x1080",
        2560.0,
        1080.0,
        false,
    ),
    shot("05b-title-details-popover-2560x1080", 2560.0, 1080.0, false),
    shot("06-stream-selector-2560x1080", 2560.0, 1080.0, false),
    shot("07-player-hud-visible-2560x1080", 2560.0, 1080.0, true),
    shot("08-player-hud-hidden-2560x1080", 2560.0, 1080.0, true),
    shot("08b-player-eof-2560x1080", 2560.0, 1080.0, true),
    shot("09-player-stats-2560x1080", 2560.0, 1080.0, true),
];

struct CaptureDriver {
    root: gpui::Entity<RootView>,
    out_dir: PathBuf,
    probe_mkv: PathBuf,
    shot_idx: usize,
    settle_frames: usize,
    matched_frames: usize,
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
            view.selector.opened_at = None;
            view.settings_open = false;
            view.library.conflicts_drawer_open = false;
            view.detail.open_popover = None;
            view.detail.open_episode_menu = None;
            view.player_state.stats_open = false;
            view.player_state.open_popover = None;
            view.player_state.eof_state = None;
            view.player_state.eof_handled = false;
            view.player_state.wake_hud();
            view.auth_busy = false;
            if let Some(p) = view.profiles.first_mut()
                && let Some(prefs) = p.playback_preferences.as_option_mut()
            {
                prefs.stream_selection_mode = Some(EnumValue::from(StreamSelectionMode::AutoBest));
            }

            if spec.name.starts_with("01-sign-in") {
                view.route = Route::Auth;
            } else if spec.name.starts_with("02b-discover") {
                view.route = Route::Browse(NavDestination::Discover);
            } else if spec.name.starts_with("02-home") {
                view.route = Route::Browse(NavDestination::Home);
            } else if spec.name.starts_with("03b-calendar-month") {
                view.calendar.mode = CalendarMode::Month;
                view.route = Route::Browse(NavDestination::Calendar);
            } else if spec.name.starts_with("03-calendar") {
                view.calendar.mode = CalendarMode::Week;
                view.route = Route::Browse(NavDestination::Calendar);
            } else if spec.name.starts_with("04b-library-conflicts") {
                view.route = Route::Browse(NavDestination::Library);
                view.library.conflicts_drawer_open = true;
            } else if spec.name.starts_with("04-library") {
                view.route = Route::Browse(NavDestination::Library);
            } else if spec.name.starts_with("05a-title-details-always-choose") {
                if let Some(p) = view.profiles.first_mut()
                    && let Some(prefs) = p.playback_preferences.as_option_mut()
                {
                    prefs.stream_selection_mode =
                        Some(EnumValue::from(StreamSelectionMode::AlwaysChoose));
                }
                view.route = Route::TitleDetails("m-1".to_owned());
            } else if spec.name.starts_with("05b-title-details-popover") {
                view.route = Route::TitleDetails("m-1".to_owned());
                view.detail.draft_progress = 5;
                view.notes_field.value = "Crisp sound design and pacing.".to_owned();
                view.detail.open_popover = Some(DetailPopover::EditNotes);
            } else if spec.name.starts_with("05-title-details") {
                view.route = Route::TitleDetails("m-1".to_owned());
            } else if spec.name.starts_with("06-stream-selector") {
                view.route = Route::TitleDetails("m-1".to_owned());
                view.selector.open = true;
                view.selector.opened_at = None;
            } else if spec.name.starts_with("07b-player-settings") {
                view.route = Route::Player;
                view.player_state.wake_hud();
                view.player_state.open_popover = Some(PlayerPopover::Settings);
            } else if spec.name.starts_with("07c-player-tracks") {
                view.route = Route::Player;
                view.player_state.wake_hud();
                view.player_state.open_popover = Some(PlayerPopover::Tracks);
            } else if spec.name.starts_with("07-player-hud-visible") {
                view.route = Route::Player;
                view.player_state.wake_hud();
                if self.video_loaded && !should_load {
                    let mut vp = view.video_player.borrow_mut();
                    if vp.state.ended {
                        vp.state.ended = false;
                        let _ = vp.load(VideoSource::Local(mkv.clone()));
                    } else {
                        let _ = vp.seek_exact(2.0);
                    }
                }
            } else if spec.name.starts_with("08b-player-eof") {
                view.route = Route::Player;
                view.player_state.next_episode = Some(NextEpisodeInfo {
                    canonical_media_id: "m-1".to_owned(),
                    canonical_episode_id: "m1-ep-7".to_owned(),
                    code_label: "Ep 7".to_owned(),
                    title: "Echoes of the Relay".to_owned(),
                    still_url: None,
                });
                view.player_state.eof_state = Some(PlaybackEofState::ReplayPrompt);
            } else if spec.name.starts_with("08-player-hud-hidden") {
                view.route = Route::Player;
                if self.video_loaded && !should_load {
                    let mut vp = view.video_player.borrow_mut();
                    if vp.state.ended {
                        vp.state.ended = false;
                        let _ = vp.load(VideoSource::Local(mkv.clone()));
                    } else {
                        let _ = vp.seek_exact(2.0);
                    }
                }
                view.player_state.hud_visible = false;
            } else if spec.name.starts_with("09-player-stats") {
                view.route = Route::Player;
                if self.video_loaded && !should_load {
                    let mut vp = view.video_player.borrow_mut();
                    if vp.state.ended {
                        vp.state.ended = false;
                        let _ = vp.load(VideoSource::Local(mkv.clone()));
                    } else {
                        let _ = vp.seek_exact(2.0);
                    }
                }
                view.player_state.wake_hud();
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
        if !size_matches && self.settle_frames < 120 {
            if self.settle_frames.is_multiple_of(10) {
                window.resize(size(px(spec.width), px(spec.height)));
            }
            self.matched_frames = 0;
            self.settle_frames += 1;
            cx.notify();
            return;
        }
        if self.matched_frames < 3 {
            self.matched_frames += 1;
            cx.notify();
            return;
        }
        if spec.needs_video {
            let is_eof_shot = spec.name.starts_with("08b-player-eof");
            let keep_hud_awake = !spec.name.starts_with("08-player-hud-hidden") && !is_eof_shot;
            let ready = self.root.update(cx, |v, _| {
                if !is_eof_shot {
                    v.player_state.eof_state = None;
                    v.player_state.eof_handled = false;
                }
                if keep_hud_awake {
                    v.player_state.wake_hud();
                } else if spec.name.starts_with("08-player-hud-hidden") {
                    v.player_state.hud_visible = false;
                }
                let mut vp = v.video_player.borrow_mut();
                let _ = vp.poll();
                if vp.state.ended && !is_eof_shot {
                    vp.state.ended = false;
                    let _ = vp.load(VideoSource::Local(self.probe_mkv.clone()));
                    return false;
                }
                vp.state.frames >= 4
                    && !vp.state.seeking
                    && (is_eof_shot || (vp.state.loaded && !vp.state.ended))
                    && vp.state.position.unwrap_or(0.0) >= 0.3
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
        self.matched_frames = 0;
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
                    oidc_loopback_port: None,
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
                    matched_frames: 0,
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

/// Real Wayland GPUI regression verifying `< 50ms` cached back-navigation with scroll
/// restoration, zero skeleton flash on cached views, and out-of-order response safety.
#[test]
#[ignore = "requires headless Wayland compositor (labwc) and libmpv"]
fn root_view_back_nav_scroll_restoration_and_out_of_order_stability() {
    use std::time::Instant;
    use suyori_contracts::buffa::MessageField;
    use suyori_contracts::suyori::api::v1::{CanonicalMedia, GetMediaResponse};
    use suyori_contracts::suyori::common::v1::{CanonicalRef, LocalizedText, MediaDomain};
    use suyori_contracts::suyori::plugin::v1::MediaMetadata;

    let metrics = ProbeRendererMetrics::default();
    let factory =
        gpui_platform::DynRendererFactory(Rc::new(ProbeWaylandRendererFactory::new(metrics)));
    let passed = Rc::new(RefCell::new(false));
    let passed_inner = passed.clone();

    gpui::application()
        .with_assets(SuyoriAssets)
        .run(move |cx: &mut App| {
            let bounds = Bounds::new(Point::default(), size(px(1440.0), px(900.0)));
            let mut options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };
            options.renderer_factory = Some(factory.clone());
            let _ = cx.open_window(options, move |window, cx| {
                let settings = Settings {
                    server_url: String::new(),
                    client_id: "suyori-desktop-stability".to_owned(),
                    ca_file: None,
                    queue_file: None,
                    oidc_loopback_port: None,
                };
                let root = cx.new(|cx| {
                    let mut view = RootView::new(settings, cx).expect("RootView::new");
                    populate_demo_state(&mut view);
                    view.route = Route::Browse(NavDestination::Home);
                    view
                });
                let root_for_frame = root.clone();
                let passed_for_frame = passed_inner.clone();
                window.on_next_frame(move |window, cx| {
                    root_for_frame.update(cx, |view, cx| {
                        // 1. Scroll Home to y = -360px, navigate to Title Details, then navigate back.
                        let home_key = ScrollRouteKey::Browse(NavDestination::Home);
                        let saved_offset = Point::new(px(0.0), px(-360.0));
                        view.scroll_handle_for(&home_key).set_offset(saved_offset);

                        // Seed detail cache for m-1 to verify instant (<50ms) open with zero skeleton.
                        if let Some(d1) = view.detail.data.clone() {
                            view.profile_caches
                                .for_profile_mut("prof-1")
                                .put_detail("m-1".to_owned(), d1);
                        }
                        let t_open = Instant::now();
                        view.open_title_details("m-1".to_owned(), cx);
                        assert!(t_open.elapsed().as_millis() < 50);
                        assert!(view.detail.data.is_some());
                        assert!(
                            !view
                                .detail
                                .load
                                .should_show_skeleton(view.detail.data.is_some(), Instant::now())
                        );

                        // 2. Out-of-order: open m-2 (seq B) after m-1 (seq A). Stale m-1 reply arrives late.
                        let seq_a = view.detail.load.current_seq();
                        view.open_title_details("m-2".to_owned(), cx);
                        let seq_b = view.detail.load.current_seq();
                        let mk_details = |id: &str, title: &str| GetMediaResponse {
                            media: MessageField::some(CanonicalMedia {
                                r#ref: MessageField::some(CanonicalRef {
                                    canonical_id: id.to_owned(),
                                    domain: EnumValue::from(MediaDomain::Anime),
                                    ..Default::default()
                                }),
                                metadata: MessageField::some(MediaMetadata {
                                    titles: vec![LocalizedText {
                                        language: "en".to_owned(),
                                        value: title.to_owned(),
                                        ..Default::default()
                                    }],
                                    ..Default::default()
                                }),
                                ..Default::default()
                            }),
                            ..Default::default()
                        };
                        // Fast B arrives first.
                        view.apply_reply(
                            crate::ui::worker::WorkerReply::MediaDetails {
                                profile_id: "prof-1".to_owned(),
                                media_id: "m-2".to_owned(),
                                details: Box::new(mk_details("m-2", "Glass Harbor")),
                                seq: seq_b,
                            },
                            cx,
                        );
                        // Delayed stale A arrives later — must NOT overwrite m-2!
                        view.apply_reply(
                            crate::ui::worker::WorkerReply::MediaDetails {
                                profile_id: "prof-1".to_owned(),
                                media_id: "m-1".to_owned(),
                                details: Box::new(mk_details("m-1", "Stale Astral Horizon")),
                                seq: seq_a,
                            },
                            cx,
                        );
                        assert_eq!(
                            view.detail
                                .data
                                .as_ref()
                                .map(|d| d.media.r#ref.canonical_id.as_str()),
                            Some("m-2"),
                            "stale out-of-order response must not overwrite active Title Details"
                        );

                        // 3. Instant back-navigation (< 50ms) restores Home scroll offset with zero skeleton.
                        let t_back = Instant::now();
                        view.go_back_to_browse(cx);
                        assert!(t_back.elapsed().as_millis() < 50);
                        assert_eq!(view.route, Route::Browse(NavDestination::Home));
                        assert_eq!(view.scroll_handle_for(&home_key).offset(), saved_offset);
                        assert!(!view.shelves_load.should_show_skeleton(
                            view.shelves_by_placement.contains_key("home"),
                            Instant::now(),
                        ));

                        *passed_for_frame.borrow_mut() = true;
                        view.video_player.borrow_mut().shutdown();
                    });
                    window.remove_window();
                    cx.quit();
                });
                root
            });
            cx.activate(true);
        });
    assert!(
        *passed.borrow(),
        "stability regression probe did not complete"
    );
}
