//! Unit and GPUI layout tests for Cinema Player drag-scrubbing bounds math,
//! unknown-duration guards, EOF auto-next/replay transitions, saved resume propagation,
//! double-click fullscreen disambiguation, cursor auto-hide, buffering HUD non-interception,
//! and auto-skip seeding + episode-change reset.

#![cfg(test)]
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, IntoElement, KeyDownEvent, Keystroke, Modifiers, Pixels, Point, Render,
    TestAppContext, Window, canvas, div, prelude::*, px, size,
};
use suyori_contracts::buffa::{EnumValue, MessageField};
use suyori_contracts::buffa_types::google::protobuf::Timestamp;
use suyori_contracts::suyori::api::v1::{
    CanonicalMedia, GetMediaResponse, LibraryEntry, PlaybackPreferences, PlaybackResumeState,
};
use suyori_contracts::suyori::common::v1::{CanonicalRef, MediaDomain};

use crate::ui::components::action_pill::{primary_pill, secondary_pill};
use crate::ui::format::format_duration;
use crate::ui::icons::IconName;
use crate::ui::image_cache::ImageCache;
use crate::ui::player::cinema_player::{
    AUTO_NEXT_COUNTDOWN_SECS, CinemaPlayerState, NextEpisodeInfo, PlaybackEofState,
    StageClickAction,
};
use crate::ui::player::eof_overlay::{render_buffering_pill, render_replay_prompt_overlay};
use crate::ui::player::hud_controls::{remaining_wall_seconds, render_player_bottom_bar};
use crate::ui::player::popovers::{format_track_label, language_display_name};
use crate::ui::player::timeline::{
    ratio_from_bounds_x, render_player_timeline, timeline_seconds_from_x, volume_from_bounds_x,
};
use crate::ui::shell::keyboard::{PlayerHotkey, map_player_hotkey};
use crate::ui::shell::playback_resume::{actionable_resume_seconds, resolve_saved_resume};
use crate::ui::shell::wire_player_popovers::format_subtitle_delay;
use crate::ui::theme::PLAYER_HUD_AUTO_HIDE_MS;
use crate::video::{MpvTrack, MpvTrackKind};

fn sample_next_ep() -> NextEpisodeInfo {
    NextEpisodeInfo {
        canonical_media_id: "media-1".to_owned(),
        canonical_episode_id: "ep-2".to_owned(),
        code_label: "Ep 2".to_owned(),
        title: "Second Horizon".to_owned(),
        still_url: None,
    }
}

fn sample_media_with_resume(
    media_id: &str,
    resume_ep_id: Option<&str>,
    position_seconds: f64,
    duration_seconds: f64,
) -> CanonicalMedia {
    CanonicalMedia {
        r#ref: MessageField::some(CanonicalRef {
            canonical_id: media_id.to_owned(),
            domain: EnumValue::from(MediaDomain::Anime),
            ..Default::default()
        }),
        profile_entry: MessageField::some(LibraryEntry {
            resume: MessageField::some(PlaybackResumeState {
                canonical_episode_id: resume_ep_id.map(str::to_owned),
                position_seconds,
                duration_seconds,
                updated_at: MessageField::some(Timestamp {
                    seconds: 1_750_000_000,
                    nanos: 0,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn drag_scrub_bounds_math_and_unknown_duration_guards() {
    let bounds = Bounds::new(Point::new(px(40.0), px(800.0)), size(px(1000.0), px(24.0)));

    assert_eq!(ratio_from_bounds_x(40.0, bounds), Some(0.0));
    assert_eq!(ratio_from_bounds_x(540.0, bounds), Some(0.5));
    assert_eq!(ratio_from_bounds_x(1040.0, bounds), Some(1.0));
    assert_eq!(ratio_from_bounds_x(-100.0, bounds), Some(0.0));
    assert_eq!(ratio_from_bounds_x(2500.0, bounds), Some(1.0));
    assert_eq!(ratio_from_bounds_x(f32::NAN, bounds), None);

    assert_eq!(timeline_seconds_from_x(540.0, bounds, 1440.0), Some(720.0));
    assert_eq!(timeline_seconds_from_x(10.0, bounds, 1440.0), Some(0.0));
    assert_eq!(
        timeline_seconds_from_x(1500.0, bounds, 1440.0),
        Some(1440.0)
    );

    // Unknown / zero / non-finite duration guards prevent NaN and bogus seeks.
    for bad_dur in [0.0, -5.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(timeline_seconds_from_x(540.0, bounds, bad_dur), None);
        assert_eq!(format_duration(bad_dur), "--:--");
    }
    assert_eq!(format_duration(1445.0), "24:05");

    // Zero-width bounds fail safely without division by zero.
    let zero_bounds = Bounds::new(Point::new(px(40.0), px(800.0)), size(px(0.0), px(24.0)));
    assert_eq!(timeline_seconds_from_x(40.0, zero_bounds, 1440.0), None);
    assert_eq!(volume_from_bounds_x(40.0, zero_bounds), None);

    // Volume bar mapping from arbitrary rendered origin.
    let vol_bounds = Bounds::new(Point::new(px(312.0), px(850.0)), size(px(76.0), px(18.0)));
    assert_eq!(volume_from_bounds_x(312.0, vol_bounds), Some(0.0));
    assert_eq!(volume_from_bounds_x(350.0, vol_bounds), Some(50.0));
    assert_eq!(volume_from_bounds_x(388.0, vol_bounds), Some(100.0));
    assert_eq!(volume_from_bounds_x(200.0, vol_bounds), Some(0.0));
    assert_eq!(volume_from_bounds_x(500.0, vol_bounds), Some(100.0));
}

#[test]
fn eof_transitions_to_auto_next_countdown_and_replay_prompt() {
    let mut state = CinemaPlayerState {
        auto_next: true,
        next_episode: Some(sample_next_ep()),
        ..Default::default()
    };

    let generation = state
        .handle_eof()
        .expect("auto_next enabled with next episode must start countdown");
    assert_eq!(
        state.eof_state,
        Some(PlaybackEofState::AutoNextCountdown {
            remaining_secs: AUTO_NEXT_COUNTDOWN_SECS,
            generation,
        })
    );
    assert!(state.eof_handled);
    assert!(state.effective_hud_visible(false, false, false));

    // Tick down 5 -> 4 -> 3 -> 2 -> 1 -> advance!
    for expected in (1..AUTO_NEXT_COUNTDOWN_SECS).rev() {
        assert!(!state.tick_auto_next(generation));
        assert_eq!(
            state.eof_state,
            Some(PlaybackEofState::AutoNextCountdown {
                remaining_secs: expected,
                generation,
            })
        );
    }
    assert!(state.tick_auto_next(generation));
    assert_eq!(state.eof_state, None);

    // Cancel during countdown transitions cleanly to ReplayPrompt and invalidates old generation.
    let mut state_cancel = CinemaPlayerState {
        auto_next: true,
        next_episode: Some(sample_next_ep()),
        ..Default::default()
    };
    let gen2 = state_cancel.handle_eof().expect("countdown");
    state_cancel.cancel_auto_next();
    assert_eq!(state_cancel.eof_state, Some(PlaybackEofState::ReplayPrompt));
    assert!(!state_cancel.tick_auto_next(gen2));

    // Auto-next disabled or no next episode lands directly on ReplayPrompt.
    let mut state_no_auto = CinemaPlayerState {
        auto_next: false,
        next_episode: Some(sample_next_ep()),
        ..Default::default()
    };
    assert_eq!(state_no_auto.handle_eof(), None);
    assert_eq!(
        state_no_auto.eof_state,
        Some(PlaybackEofState::ReplayPrompt)
    );

    let mut state_last_ep = CinemaPlayerState {
        auto_next: true,
        next_episode: None,
        ..Default::default()
    };
    assert_eq!(state_last_ep.handle_eof(), None);
    assert_eq!(
        state_last_ep.eof_state,
        Some(PlaybackEofState::ReplayPrompt)
    );

    // Polling while `vp.state.ended == true` after requesting Replay / Next Episode must NOT
    // re-trigger EOF until `reset_for_episode()` runs when the new stream actually starts.
    state_last_ep.prepare_for_pending_episode();
    assert_eq!(state_last_ep.eof_state, None);
    assert!(
        state_last_ep.eof_handled,
        "eof_handled must stay true while ResolvePlayback is in flight"
    );
    let simulated_ended = true;
    if simulated_ended && !state_last_ep.eof_handled {
        let _ = state_last_ep.handle_eof();
    }
    assert_eq!(
        state_last_ep.eof_state, None,
        "stale vp.state.ended during pending replay/next transition must not re-open EOF overlay"
    );
    // Once the new stream loads, `reset_for_episode` re-arms EOF detection.
    state_last_ep.reset_for_episode();
    assert!(!state_last_ep.eof_handled);
}

#[test]
fn saved_episode_progress_propagates_to_autobest_with_threshold_guards() {
    let media = sample_media_with_resume("media-1", Some("ep-3"), 420.0, 1440.0);
    let details = GetMediaResponse {
        media: MessageField::some(media.clone()),
        episode_progress: vec![
            PlaybackResumeState {
                canonical_episode_id: Some("ep-2".to_owned()),
                position_seconds: 615.5,
                duration_seconds: 1440.0,
                updated_at: MessageField::some(Timestamp {
                    seconds: 1_750_000_100,
                    nanos: 0,
                    ..Default::default()
                }),
                ..Default::default()
            },
            // Near-complete episode (within final 15s) should restart from 0:00, not credits.
            PlaybackResumeState {
                canonical_episode_id: Some("ep-1".to_owned()),
                position_seconds: 1432.0,
                duration_seconds: 1440.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let empty_local = HashMap::new();
    // Explicit episode resolves server `episode_progress`.
    assert_eq!(
        resolve_saved_resume(&empty_local, Some(&details), &media, Some("ep-2")),
        (Some("ep-2".to_owned()), Some(615.5))
    );
    // Near-EOF saved progress does not resume into the final 8 seconds.
    assert_eq!(
        resolve_saved_resume(&empty_local, Some(&details), &media, Some("ep-1")),
        (Some("ep-1".to_owned()), None)
    );
    // Home / Continue Watching launch (`episode_id: None`) inherits profile_entry.resume episode & timestamp.
    assert_eq!(
        resolve_saved_resume(&empty_local, None, &media, None),
        (Some("ep-3".to_owned()), Some(420.0))
    );
    // Local in-session position takes precedence over older server snapshot.
    let mut local = HashMap::new();
    local.insert("ep-2".to_owned(), 705.0);
    assert_eq!(
        resolve_saved_resume(&local, Some(&details), &media, Some("ep-2")),
        (Some("ep-2".to_owned()), Some(705.0))
    );
    assert_eq!(actionable_resume_seconds(9.5, 1440.0), None);
    assert_eq!(actionable_resume_seconds(11.0, 1440.0), Some(11.0));
}

#[test]
fn double_click_disambiguates_fullscreen_from_single_click_toggle_pause() {
    let mut state = CinemaPlayerState::default();

    let first = state.register_stage_click(1, false);
    let StageClickAction::ScheduleTogglePause(gen1) = first else {
        panic!("expected scheduled toggle pause on single click, got {first:?}");
    };
    // Second click arrives quickly -> triggers ToggleFullscreen and cancels pending pause!
    assert_eq!(
        state.register_stage_click(2, false),
        StageClickAction::ToggleFullscreen
    );
    assert!(
        !state.take_pending_toggle_pause(gen1),
        "double-click must cancel pending single-click pause so video does not stay paused"
    );

    // Uninterrupted single click completes after debounce window.
    let StageClickAction::ScheduleTogglePause(gen2) = state.register_stage_click(1, false) else {
        panic!("expected scheduled toggle pause");
    };
    assert!(state.take_pending_toggle_pause(gen2));

    // Explicit Play/Pause button or Space hotkey cancels any pending stage single-click toggle.
    let StageClickAction::ScheduleTogglePause(gen3) = state.register_stage_click(1, false) else {
        panic!("expected scheduled toggle pause");
    };
    state.cancel_pending_stage_click();
    assert!(!state.take_pending_toggle_pause(gen3));
}

#[test]
fn auto_skip_seeding_and_episode_change_reset_and_cursor_buffering_rules() {
    let mut state = CinemaPlayerState::default();
    let prefs = PlaybackPreferences {
        auto_skip_intro: true,
        auto_skip_outro: true,
        ..Default::default()
    };
    state.seed_auto_skip_from_preferences(Some(&prefs));
    assert!(state.auto_skip_intro);
    assert!(state.auto_skip_outro);

    // Independent seeding when only outro is enabled.
    let outro_only = PlaybackPreferences {
        auto_skip_intro: false,
        auto_skip_outro: true,
        ..Default::default()
    };
    state.seed_auto_skip_from_preferences(Some(&outro_only));
    assert!(!state.auto_skip_intro);
    assert!(state.auto_skip_outro);

    // Episode switch resets `last_auto_skipped_end` and per-episode guards.
    state.last_auto_skipped_end = Some(90.0);
    state.up_next_dismissed = true;
    state.eof_handled = true;
    state.eof_state = Some(PlaybackEofState::ReplayPrompt);
    state.reset_for_episode();
    assert_eq!(state.last_auto_skipped_end, None);
    assert!(!state.up_next_dismissed);
    assert!(!state.eof_handled);
    assert_eq!(state.eof_state, None);

    // Buffering holds HUD open and keeps cursor visible even past inactivity window.
    state.last_activity = Instant::now() - Duration::from_millis(PLAYER_HUD_AUTO_HIDE_MS + 500);
    assert!(!state.update_auto_hide(false, true, false));
    assert!(state.hud_visible);
    assert!(!state.should_hide_cursor(false, true, false));

    // Active playback without buffering hides HUD and allows cursor auto-hide.
    assert!(state.update_auto_hide(false, false, false));
    assert!(!state.hud_visible);
    assert!(state.should_hide_cursor(false, false, false));

    // Pausing immediately restores HUD and cursor visibility.
    assert!(state.update_auto_hide(true, false, false));
    assert!(state.hud_visible);
    assert!(!state.should_hide_cursor(true, false, false));
}

#[test]
fn player_hotkeys_ignore_ctrl_chords_except_stats() {
    let ctrl_c = KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers {
                control: true,
                ..Default::default()
            },
            key: "c".into(),
            key_char: None,
        },
        is_held: false,
        prefer_character_input: false,
    };
    assert_eq!(map_player_hotkey(&ctrl_c), None);

    let plain_c = KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers::default(),
            key: "c".into(),
            key_char: Some("c".into()),
        },
        is_held: false,
        prefer_character_input: false,
    };
    assert_eq!(
        map_player_hotkey(&plain_c),
        Some(PlayerHotkey::ToggleSubtitles)
    );
}

struct PlayerLayoutHarness {
    cache: ImageCache,
    width: f32,
    height: f32,
    duration: f64,
    timeline_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    buffering_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

impl Render for PlayerLayoutHarness {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let timeline = render_player_timeline(
            120.0,
            self.duration,
            30.0,
            self.width - 48.0,
            None,
            None,
            self.timeline_bounds.clone(),
            &[],
            &[],
            None,
            &self.cache,
            |_, _, _| {},
            |_, _, _| {},
            |_, _, _| {},
        )
        .into_any_element();

        let bottom = render_player_bottom_bar(
            timeline,
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
            None,
            div().w(px(110.0)).h(px(36.0)).into_any_element(),
            120.0,
            self.duration,
            1.0,
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
            div().w(px(36.0)).h(px(36.0)).into_any_element(),
        );

        let buf_slot = self.buffering_bounds.clone();
        let buffering = render_buffering_pill().child(
            canvas(
                move |bounds, _, _| {
                    *buf_slot.borrow_mut() = Some(bounds);
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        );

        div()
            .w(px(self.width))
            .h(px(self.height))
            .relative()
            .child(buffering)
            .child(bottom)
    }
}

#[gpui::test]
fn timeline_captures_real_bounds_and_buffering_band_clears_hud(cx: &mut TestAppContext) {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let (tx, _rx) = async_channel::bounded(1);
    let cache = ImageCache::new(rt.handle().clone(), None, tx);

    for (width, height) in [(1440.0_f32, 900.0_f32), (2560.0_f32, 1080.0_f32)] {
        let timeline_bounds = Rc::new(Cell::new(None));
        let buffering_bounds = Rc::new(RefCell::new(None));

        let (view, visual_cx) = cx.add_window_view(|_, _| PlayerLayoutHarness {
            cache: cache.clone(),
            width,
            height,
            duration: 1440.0,
            timeline_bounds: timeline_bounds.clone(),
            buffering_bounds: buffering_bounds.clone(),
        });
        visual_cx.update(|window, _| {
            window.resize(size(px(width), px(height)));
        });
        visual_cx.run_until_parked();
        visual_cx.refresh().expect("draw with duration");

        let tb = timeline_bounds.get().expect("timeline bounds captured");
        assert!(
            (f32::from(tb.origin.x) - 24.0).abs() < 1.0
                && (f32::from(tb.size.width) - (width - 48.0)).abs() < 2.0,
            "timeline rail should match padded stage width ({width}): {tb:?}"
        );
        let mid_x = f32::from(tb.origin.x) + f32::from(tb.size.width) * 0.5;
        let mid_sec = timeline_seconds_from_x(mid_x, tb, 1440.0).expect("midpoint seek");
        assert!((mid_sec - 720.0).abs() < 1.0);

        let bb = buffering_bounds
            .borrow()
            .expect("buffering band bounds captured");
        let bb_top = f32::from(bb.origin.y);
        let bb_bottom = bb_top + f32::from(bb.size.height);
        assert!(
            bb_top >= 124.0 && bb_bottom <= height - 148.0,
            "buffering band must remain clear of top (124px) and bottom (148px) HUD bars at {width}x{height}: {bb:?}"
        );

        // Also render cleanly when duration == 0.0 (before metadata loads).
        visual_cx.update(|_, cx| {
            view.update(cx, |h, cx| {
                h.duration = 0.0;
                cx.notify();
            });
        });
        visual_cx.run_until_parked();
        visual_cx.refresh().expect("draw with zero duration");
        assert_eq!(timeline_seconds_from_x(mid_x, tb, 0.0), None);
    }
}

#[test]
fn timeline_release_guard_speed_remaining_delay_and_track_labels() {
    // Releasing mouse over timeline when NOT scrubbing (e.g. ending volume drag) never seeks.
    let mut state = CinemaPlayerState {
        dragging_volume: true,
        ..Default::default()
    };
    assert_eq!(state.finish_timeline_release(420.0), None);
    assert_eq!(state.scrubbing_timeline_seconds, None);

    // Releasing after starting a real timeline scrub commits the release target
    // and clears `hover_timeline_seconds` so HUD/cursor auto-hide resumes cleanly.
    state.scrubbing_timeline_seconds = Some(300.0);
    state.hover_timeline_seconds = Some(300.0);
    state.dragging_volume = false;
    assert_eq!(state.finish_timeline_release(420.0), Some(420.0));
    assert_eq!(state.finish_scrub_commit(), Some(420.0));
    assert_eq!(state.scrubbing_timeline_seconds, None);
    assert_eq!(state.hover_timeline_seconds, None);
    assert!(!state.should_hold_hud_open(false, false, false));

    // EOF also clears lingering hover preview.
    state.hover_timeline_seconds = Some(600.0);
    let _ = state.handle_eof();
    assert_eq!(state.hover_timeline_seconds, None);

    // Audible volume restore remembers last non-zero volume and falls back to 50%.
    let mut vol_state = CinemaPlayerState {
        last_nonzero_volume: 0.0,
        ..Default::default()
    };
    assert_eq!(vol_state.audible_restore_volume(), 50.0);
    vol_state.record_audible_volume(72.0);
    vol_state.record_audible_volume(0.0);
    assert_eq!(vol_state.audible_restore_volume(), 72.0);

    // Speed-adjusted remaining seconds for `Ends at HH:MM`.
    assert!((remaining_wall_seconds(200.0, 1400.0, 1.0) - 1200.0).abs() < 0.01);
    assert!((remaining_wall_seconds(200.0, 1400.0, 2.0) - 600.0).abs() < 0.01);
    assert!((remaining_wall_seconds(200.0, 1400.0, 0.5) - 2400.0).abs() < 0.01);
    assert_eq!(remaining_wall_seconds(200.0, 0.0, 1.5), 0.0);

    // Clean subtitle delay zero formatting (no `+0.0s`).
    assert_eq!(format_subtitle_delay(0.0), "0.0s");
    assert_eq!(format_subtitle_delay(-0.0), "0.0s");
    assert_eq!(format_subtitle_delay(0.5), "+0.5s");
    assert_eq!(format_subtitle_delay(-1.5), "-1.5s");

    // Human-readable ISO 639-1/2 track language names.
    assert_eq!(language_display_name("eng"), Some("English"));
    assert_eq!(language_display_name("jpn"), Some("Japanese"));
    assert_eq!(language_display_name("fra"), Some("French"));
    assert_eq!(language_display_name("fre"), Some("French"));
    let untitled_jpn = MpvTrack {
        id: 1,
        kind: MpvTrackKind::Audio,
        title: String::new(),
        lang: "jpn".to_owned(),
        codec: "aac".to_owned(),
        selected: true,
        external: false,
    };
    assert_eq!(
        format_track_label(&untitled_jpn),
        ("Japanese".to_owned(), "AAC".to_owned())
    );
    let titled_eng = MpvTrack {
        id: 2,
        kind: MpvTrackKind::Subtitle,
        title: "Signs & Songs".to_owned(),
        lang: "eng".to_owned(),
        codec: "ass".to_owned(),
        selected: true,
        external: false,
    };
    assert_eq!(
        format_track_label(&titled_eng),
        ("Signs & Songs".to_owned(), "English · ASS".to_owned())
    );
}

struct EofReplayBoundsHarness {
    bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>,
}

impl Render for EofReplayBoundsHarness {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let track = |tag: &'static str, child: gpui::AnyElement| {
            let map = self.bounds.clone();
            div()
                .relative()
                .child(child)
                .child(
                    canvas(
                        move |b, _, _| {
                            map.borrow_mut().insert(tag, b);
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .into_any_element()
        };
        let next = track(
            "next",
            primary_pill("eof-next", "Next: Ep 7", Some(IconName::SkipForward)).into_any_element(),
        );
        let replay = track(
            "replay",
            secondary_pill("eof-replay", "Replay", Some(IconName::RotateCcw)).into_any_element(),
        );
        let back = track(
            "back",
            secondary_pill("eof-back", "Back", Some(IconName::ArrowLeft)).into_any_element(),
        );
        div()
            .w(px(1440.0))
            .h(px(900.0))
            .relative()
            .child(render_replay_prompt_overlay(
                "Astral Horizon",
                "Ep 6 · Beyond the Beacon",
                next,
                Some(replay),
                back,
            ))
    }
}

#[gpui::test]
fn eof_replay_three_button_row_fits_cleanly_without_overlap(cx: &mut TestAppContext) {
    let bounds: Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>> =
        Rc::new(RefCell::new(HashMap::new()));
    let (_view, visual_cx) = cx.add_window_view(|_, _| EofReplayBoundsHarness {
        bounds: bounds.clone(),
    });
    visual_cx.run_until_parked();
    visual_cx.refresh().expect("draw eof replay");

    let map = bounds.borrow();
    let next = map["next"];
    let replay = map["replay"];
    let back = map["back"];

    // All three pills must share one clean horizontal row without overlapping or wrapping vertically.
    assert!((f32::from(next.origin.y) - f32::from(replay.origin.y)).abs() < 1.0);
    assert!((f32::from(replay.origin.y) - f32::from(back.origin.y)).abs() < 1.0);
    let next_right = f32::from(next.origin.x) + f32::from(next.size.width);
    let replay_right = f32::from(replay.origin.x) + f32::from(replay.size.width);
    assert!(next_right + 8.0 <= f32::from(replay.origin.x));
    assert!(replay_right + 8.0 <= f32::from(back.origin.x));
}
