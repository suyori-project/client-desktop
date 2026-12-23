//! Automated GPUI visual stability & multi-viewport (`1440x900`, `2560x1080`) layout
//! regression tests (runs unconditionally in `cargo test` with zero `libmpv`/Wayland dependency).
//!
//! Verifies:
//! - Zero control displacement (`0.0px`) on Title Details and Library when late `SyncConflict` arrives.
//! - Frosted Versions sheet sticky header has zero Refresh/Close overlap and zero clipping.
//! - Mode-aware Play/Versions controls (`ALWAYS_CHOOSE` hides split-chevron & standalone Versions;
//!   `AUTO_PLAY` renders compact split-chevron on Play pill).
//! - Artificially delayed (`< 150ms` vs `>= 150ms`) and out-of-order response handling.
//! - Per-profile cache isolation & scroll position restoration.

#![cfg(test)]
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, Context, IntoElement, Pixels, Point, Render, TestAppContext, Window,
    canvas, div, prelude::*, px, size,
};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::suyori::api::v1::{
    CanonicalMedia, GetMediaResponse, RankedStreamOption, StreamSelectionMode, SyncConflict,
};
use suyori_contracts::suyori::common::v1::{
    CanonicalRef, DeliveryMode, EpisodeRef, LocalizedText, MediaDomain,
};
use suyori_contracts::suyori::plugin::v1::{AvailabilityState, EpisodeMetadata, MediaMetadata};

use crate::ui::components::action_pill::{
    filter_chip, icon_button, primary_pill, primary_split_chevron, primary_split_main,
    primary_split_pill,
};
use crate::ui::components::text_input::{TextFieldState, text_field_box};
use crate::ui::icons::IconName;
use crate::ui::image_cache::ImageCache;
use crate::ui::player::stream_selector::{
    StreamSelectorState, modal_header_icon, render_stream_row, render_stream_selector_modal,
};
use crate::ui::shell::nav_rail::NavDestination;
use crate::ui::stability::{DeferredLoad, ProfileCacheStore, ScrollRouteKey};
use crate::ui::views::detail::episode_grid::{
    episode_more_btn, episode_visual_state, render_episode_card, render_episode_section,
};
use crate::ui::views::detail::title_details::{
    TitleDetailState, detail_popover_card, render_title_details, score_pill_button,
    status_dropdown_pill,
};
use crate::ui::views::library_view::{
    LibraryTab, conflict_count_pill, library_sync_button, library_tab_button, render_library_view,
};

type BoundsMap = Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>;

fn track_bounds(tag: &'static str, map: BoundsMap, child: AnyElement) -> AnyElement {
    div()
        .relative()
        .child(child)
        .child(
            canvas(
                move |bounds, _, _| {
                    map.borrow_mut().insert(tag, bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .into_any_element()
}

fn sample_details() -> GetMediaResponse {
    let cref = CanonicalRef {
        canonical_id: "m-stab-1".to_owned(),
        domain: EnumValue::from(MediaDomain::Anime),
        ..Default::default()
    };
    let media = CanonicalMedia {
        r#ref: MessageField::some(cref),
        metadata: MessageField::some(MediaMetadata {
            titles: vec![LocalizedText {
                language: "en".to_owned(),
                value: "Astral Horizon".to_owned(),
                ..Default::default()
            }],
            synopses: vec![LocalizedText {
                language: "en".to_owned(),
                value: "A short two-line synopsis that fits cleanly without overflow.".to_owned(),
                ..Default::default()
            }],
            release_year: Some(2026),
            total_episodes: Some(12),
            ..Default::default()
        }),
        ..Default::default()
    };
    let episodes = vec![EpisodeMetadata {
        episode_ref: MessageField::some(EpisodeRef {
            canonical_episode_id: "ep-1".to_owned(),
            episode_number: Some(1),
            ..Default::default()
        }),
        titles: vec![LocalizedText {
            language: "en".to_owned(),
            value: "Departure".to_owned(),
            ..Default::default()
        }],
        runtime_seconds: Some(1440),
        ..Default::default()
    }];
    GetMediaResponse {
        media: MessageField::some(media),
        episodes,
        ..Default::default()
    }
}

struct DetailStabilityHarness {
    details: GetMediaResponse,
    cache: ImageCache,
    mode: StreamSelectionMode,
    has_conflict: bool,
    open_popover: bool,
    is_ultrawide: bool,
    bounds: BoundsMap,
}

impl Render for DetailStabilityHarness {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let state = TitleDetailState::default();
        let primary_raw = if self.mode == StreamSelectionMode::AlwaysChoose {
            primary_pill("det-play", "Play Ep 1", Some(IconName::Play)).into_any_element()
        } else {
            let main = primary_split_main("det-play", "Play Ep 1", Some(IconName::Play))
                .into_any_element();
            let chev = track_bounds(
                "split_chevron",
                self.bounds.clone(),
                primary_split_chevron("det-chev").into_any_element(),
            );
            primary_split_pill(main, chev).into_any_element()
        };
        let primary = track_bounds("primary_cta", self.bounds.clone(), primary_raw);
        let status = track_bounds(
            "status_pill",
            self.bounds.clone(),
            status_dropdown_pill(None).into_any_element(),
        );
        let score = score_pill_button(Some(90)).into_any_element();
        let edit =
            icon_button("det-edit", IconName::SlidersHorizontal, 44.0, false).into_any_element();
        let back = icon_button("det-back", IconName::ArrowLeft, 36.0, false).into_any_element();
        let conflict = self
            .has_conflict
            .then(|| conflict_count_pill(1).into_any_element());
        let active_popover = self.open_popover.then(|| {
            track_bounds(
                "detail_popover",
                self.bounds.clone(),
                detail_popover_card(
                    div()
                        .h(px(140.0))
                        .child("Episodes watched")
                        .into_any_element(),
                )
                .into_any_element(),
            )
        });

        let ep = &self.details.episodes[0];
        let vis = episode_visual_state(&self.details, ep, Some("ep-1"));
        let card_w = if self.is_ultrawide { 740.0 } else { 640.0 };
        let ep_card = track_bounds(
            "episode_0",
            self.bounds.clone(),
            render_episode_card(
                0,
                &self.details.media,
                ep,
                &vis,
                card_w,
                &self.cache,
                episode_more_btn(0).into_any_element(),
                None,
            )
            .into_any_element(),
        );
        let ep_sec = render_episode_section(
            1,
            Vec::new(),
            filter_chip("ep-sort", "Oldest first", false).into_any_element(),
            None,
            vec![ep_card],
        )
        .into_any_element();

        render_title_details(
            &self.details,
            &state,
            &self.cache,
            self.is_ultrawide,
            back,
            primary,
            status,
            score,
            edit,
            None,
            active_popover,
            conflict,
            Some(ep_sec),
            Vec::new(),
        )
    }
}

struct VersionsHeaderHarness {
    state: StreamSelectorState,
    bounds: BoundsMap,
}

impl Render for VersionsHeaderHarness {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let refresh = track_bounds(
            "refresh_btn",
            self.bounds.clone(),
            modal_header_icon("ss-refresh", IconName::RefreshCw).into_any_element(),
        );
        let close = track_bounds(
            "close_btn",
            self.bounds.clone(),
            modal_header_icon("ss-close", IconName::X).into_any_element(),
        );
        let rows: Vec<AnyElement> = self
            .state
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| render_stream_row(i, o, false, None, None).into_any_element())
            .collect();
        let sheet = track_bounds(
            "sheet",
            self.bounds.clone(),
            render_stream_selector_modal(
                &self.state,
                false,
                1.0,
                refresh,
                close,
                None,
                Vec::new(),
                rows,
                None,
            )
            .into_any_element(),
        );
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(sheet)
    }
}

struct LibraryStabilityHarness {
    has_conflict: bool,
    is_ultrawide: bool,
    bounds: BoundsMap,
}

impl Render for LibraryStabilityHarness {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let field = TextFieldState::new("", "Filter library…");
        let filter = track_bounds(
            "lib_filter",
            self.bounds.clone(),
            text_field_box("lib-f", &field, Some(IconName::Search))
                .h(px(36.0))
                .into_any_element(),
        );
        let sort = track_bounds(
            "lib_sort",
            self.bounds.clone(),
            filter_chip("lib-s", "Sort: Recently updated", false).into_any_element(),
        );
        let sync = track_bounds(
            "lib_sync",
            self.bounds.clone(),
            library_sync_button(false).into_any_element(),
        );
        let conflict = self
            .has_conflict
            .then(|| conflict_count_pill(2).into_any_element());
        let tabs: Vec<AnyElement> = LibraryTab::ALL
            .into_iter()
            .map(|t| library_tab_button(t, 0, t == LibraryTab::Watching).into_any_element())
            .collect();
        render_library_view(
            false,
            filter,
            sort,
            conflict,
            sync,
            tabs,
            Vec::new(),
            None,
            Vec::new(),
            None,
            self.is_ultrawide,
        )
    }
}

#[gpui::test]
fn title_details_and_library_have_zero_control_displacement_on_late_conflicts_across_viewports(
    cx: &mut TestAppContext,
) {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let (tx, _rx) = async_channel::bounded(1);
    let img_cache = ImageCache::new(rt.handle().clone(), None, tx);

    for (width, height, is_ultrawide) in [(1440.0, 900.0, false), (2560.0, 1080.0, true)] {
        let bounds: BoundsMap = Rc::new(RefCell::new(HashMap::new()));
        let (view, visual_cx) = cx.add_window_view(|_, cx| {
            let _ = cx;
            DetailStabilityHarness {
                details: sample_details(),
                cache: img_cache.clone(),
                mode: StreamSelectionMode::AutoBest,
                has_conflict: false,
                open_popover: false,
                is_ultrawide,
                bounds: bounds.clone(),
            }
        });
        visual_cx.update(|window, _| {
            window.resize(size(px(width), px(height)));
        });
        visual_cx.run_until_parked();
        visual_cx.refresh().expect("initial draw");

        let before = bounds.borrow().clone();
        assert!(before.contains_key("primary_cta"));
        assert!(before.contains_key("split_chevron"));
        assert!(before.contains_key("status_pill"));
        assert!(before.contains_key("episode_0"));

        // Simulate late SyncConflict arrival — controls MUST NOT shift by even 0.01px!
        visual_cx.update(|_, cx| {
            view.update(cx, |h, cx| {
                h.has_conflict = true;
                cx.notify();
            });
        });
        visual_cx.run_until_parked();
        visual_cx.refresh().expect("post-conflict draw");
        let after = bounds.borrow().clone();

        for key in ["primary_cta", "status_pill", "episode_0"] {
            let b0 = before[key];
            let b1 = after[key];
            assert!(
                (f32::from(b0.origin.x) - f32::from(b1.origin.x)).abs() < 0.01
                    && (f32::from(b0.origin.y) - f32::from(b1.origin.y)).abs() < 0.01,
                "control `{key}` displaced at {width}x{height}: before={b0:?} after={b1:?}"
            );
        }

        // Open DetailPopover (Status/Score/EditNotes) — must float cleanly beneath
        // #detail-hero-actions with < 0.01px displacement of hero controls and episodes!
        visual_cx.update(|_, cx| {
            view.update(cx, |h, cx| {
                h.open_popover = true;
                cx.notify();
            });
        });
        visual_cx.run_until_parked();
        visual_cx.refresh().expect("popover-open draw");
        let after_pop = bounds.borrow().clone();
        let pop_bounds = after_pop
            .get("detail_popover")
            .copied()
            .expect("floating detail popover bounds recorded");
        let cta_bottom = f32::from(before["primary_cta"].origin.y)
            + f32::from(before["primary_cta"].size.height);
        assert!(
            f32::from(pop_bounds.origin.y) >= cta_bottom,
            "detail popover should float below #detail-hero-actions at {width}x{height}: cta_bottom={cta_bottom} pop={pop_bounds:?}"
        );
        for key in ["primary_cta", "status_pill", "episode_0"] {
            let b0 = before[key];
            let b1 = after_pop[key];
            assert!(
                (f32::from(b0.origin.x) - f32::from(b1.origin.x)).abs() < 0.01
                    && (f32::from(b0.origin.y) - f32::from(b1.origin.y)).abs() < 0.01,
                "opening DetailPopover displaced `{key}` at {width}x{height}: before={b0:?} after={b1:?}"
            );
        }

        // Switch to ALWAYS_CHOOSE: split_chevron must disappear cleanly.
        bounds.borrow_mut().clear();
        visual_cx.update(|_, cx| {
            view.update(cx, |h, cx| {
                h.mode = StreamSelectionMode::AlwaysChoose;
                cx.notify();
            });
        });
        visual_cx.run_until_parked();
        visual_cx.refresh().expect("always-choose draw");
        assert!(bounds.borrow().contains_key("primary_cta"));
        assert!(
            !bounds.borrow().contains_key("split_chevron"),
            "ALWAYS_CHOOSE must not render split chevron"
        );

        // Library late conflict arrival must not shift right-side controls.
        let lib_bounds: BoundsMap = Rc::new(RefCell::new(HashMap::new()));
        let (lib_view, lib_cx) = cx.add_window_view(|_, _| LibraryStabilityHarness {
            has_conflict: false,
            is_ultrawide,
            bounds: lib_bounds.clone(),
        });
        lib_cx.update(|window, _| {
            window.resize(size(px(width), px(height)));
        });
        lib_cx.run_until_parked();
        lib_cx.refresh().expect("library before draw");
        let lb0 = lib_bounds.borrow().clone();

        lib_cx.update(|_, cx| {
            lib_view.update(cx, |h, cx| {
                h.has_conflict = true;
                cx.notify();
            });
        });
        lib_cx.run_until_parked();
        lib_cx.refresh().expect("library after draw");
        let lb1 = lib_bounds.borrow().clone();

        for key in ["lib_filter", "lib_sort", "lib_sync"] {
            let b0 = lb0[key];
            let b1 = lb1[key];
            assert!(
                (f32::from(b0.origin.x) - f32::from(b1.origin.x)).abs() < 0.01
                    && (f32::from(b0.origin.y) - f32::from(b1.origin.y)).abs() < 0.01,
                "library control `{key}` displaced at {width}x{height}: before={b0:?} after={b1:?}"
            );
        }
    }
}

#[gpui::test]
fn frosted_versions_sheet_header_buttons_never_overlap_or_clip_across_viewports(
    cx: &mut TestAppContext,
) {
    for (width, height) in [(1440.0, 900.0), (2560.0, 1080.0)] {
        let bounds: BoundsMap = Rc::new(RefCell::new(HashMap::new()));
        let mut state = StreamSelectorState {
            open: true,
            title: "An Exceptionally Long Anime Series Title That Must Ellipsize Cleanly Without Pushing Header Controls".to_owned(),
            subtitle: "S02E14 · Beyond the Outer Relay Beacon".to_owned(),
            options: vec![RankedStreamOption {
                option_id: "opt-1".to_owned(),
                release_title: "[Group] Show - 14 (2160p HEVC 10bit REMUX).mkv".to_owned(),
                height: Some(2160),
                source_tier: Some("remux".to_owned()),
                availability: EnumValue::from(AvailabilityState::InstantCached),
                predicted_mode: EnumValue::from(DeliveryMode::DirectStream),
                ..Default::default()
            }],
            ..StreamSelectorState::default()
        };
        let _ = state.load.finish(0);

        let (_view, visual_cx) = cx.add_window_view(|_, _| VersionsHeaderHarness {
            state,
            bounds: bounds.clone(),
        });
        visual_cx.update(|window, _| {
            window.resize(size(px(width), px(height)));
        });
        visual_cx.run_until_parked();
        visual_cx.refresh().expect("versions sheet draw");

        let map = bounds.borrow();
        let sheet = map["sheet"];
        let refresh = map["refresh_btn"];
        let close = map["close_btn"];

        let refresh_right = f32::from(refresh.origin.x) + f32::from(refresh.size.width);
        let close_left = f32::from(close.origin.x);
        let close_right = close_left + f32::from(close.size.width);
        let sheet_right = f32::from(sheet.origin.x) + f32::from(sheet.size.width);

        assert!(
            refresh_right + 8.0 <= close_left,
            "Refresh and Close buttons overlapped at {width}x{height}: refresh={refresh:?} close={close:?}"
        );
        assert!(
            close_right <= sheet_right - 16.0,
            "Close button clipped against modal edge at {width}x{height}: close={close:?} sheet={sheet:?}"
        );
    }
}

#[test]
fn delayed_and_out_of_order_responses_and_profile_scroll_cache_behave_deterministically() {
    let mut load = DeferredLoad::default();
    let t0 = Instant::now();
    let seq_1 = load.begin(t0);
    // Artificially delayed < 150ms: never flashes skeleton.
    assert!(!load.should_show_skeleton(false, t0 + Duration::from_millis(100)));
    // Exceeds 150ms cold load: displays exact-geometry skeleton.
    assert!(load.should_show_skeleton(false, t0 + Duration::from_millis(160)));
    // Superseded by newer request seq_2 before seq_1 finishes.
    let seq_2 = load.begin(t0 + Duration::from_millis(180));
    assert!(load.finish(seq_2));
    // Stale delayed seq_1 arrives out-of-order and is rejected.
    assert!(!load.finish(seq_1));

    // Per-profile cache preserves scroll & details independently.
    let mut caches = ProfileCacheStore::default();
    let key = ScrollRouteKey::Browse(NavDestination::Home);
    let offset = Point::new(px(0.0), px(-512.0));
    caches
        .for_profile_mut("p1")
        .save_scroll(key.clone(), offset);
    caches
        .for_profile_mut("p1")
        .put_detail("m-1".to_owned(), sample_details());
    caches.for_profile_mut("p1").conflicts = Some(vec![SyncConflict {
        conflict_id: "c1".to_owned(),
        plugin_display_name: "Primary Tracker".to_owned(),
        ..Default::default()
    }]);

    assert_eq!(
        caches.for_profile("p1").and_then(|c| c.saved_scroll(&key)),
        Some(offset)
    );
    assert!(caches.for_profile("p2").is_none());
}
