//! Immersive Cinema Player state, auto-hide controller (`2.8s`), EOF state machine,
//! double-click disambiguation, and keyboard shortcut mapping.

#![forbid(unsafe_code)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{Bounds, Pixels};
use suyori_contracts::suyori::api::v1::{PlaybackPreferences, WatchTogetherRoom};
use suyori_contracts::suyori::common::v1::MediaDomain;

use super::popovers::{PlayerPopover, TracksTab};
use crate::app::{ActivePlaybackSession, SkipSegmentTrigger};
use crate::ui::theme::PLAYER_HUD_AUTO_HIDE_MS;

/// Default auto-next countdown length in seconds when an episode reaches EOF.
pub(crate) const AUTO_NEXT_COUNTDOWN_SECS: u8 = 5;

/// Short single-click vs double-click disambiguation window on the video stage.
pub(crate) const STAGE_DOUBLE_CLICK_DELAY: Duration = Duration::from_millis(220);

/// Metadata about the next sequential episode for the floating `Up Next` card.
#[derive(Debug, Clone)]
pub(crate) struct NextEpisodeInfo {
    pub canonical_media_id: String,
    pub canonical_episode_id: String,
    pub code_label: String,
    pub title: String,
    pub still_url: Option<String>,
}

/// Active end-of-file completion state once `libmpv` reports `END_FILE_EOF`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PlaybackEofState {
    /// Countdown before automatically advancing to the next episode.
    AutoNextCountdown { remaining_secs: u8, generation: u64 },
    /// Playback completed without auto-next; present a Replay (and optional Next/Back) prompt.
    ReplayPrompt,
}

/// Decoded action for clicks on the Cinema Player video stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageClickAction {
    DismissPopover,
    ScheduleTogglePause(u64),
    ToggleFullscreen,
    Ignored,
}

/// Live Cinema Player HUD & interaction state.
pub(crate) struct CinemaPlayerState {
    pub session: Option<ActivePlaybackSession>,
    pub media_domain: Option<(String, MediaDomain)>,
    pub series_title: String,
    pub episode_subtitle: String,
    pub next_episode: Option<NextEpisodeInfo>,
    pub up_next_dismissed: bool,
    pub hud_visible: bool,
    pub cursor_hidden: bool,
    pub last_activity: Instant,
    pub hover_timeline_seconds: Option<f64>,
    pub scrubbing_timeline_seconds: Option<f64>,
    pub dragging_volume: bool,
    pub last_nonzero_volume: f64,
    pub timeline_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub open_popover: Option<PlayerPopover>,
    pub tracks_tab: TracksTab,
    pub stats_open: bool,
    pub auto_next: bool,
    pub auto_skip_intro: bool,
    pub auto_skip_outro: bool,
    pub active_room: Option<WatchTogetherRoom>,
    pub recovery_error: Option<String>,
    pub last_reported_at: Instant,
    pub last_auto_skipped_end: Option<f64>,
    pub pending_click_gen: u64,
    pub eof_state: Option<PlaybackEofState>,
    pub eof_handled: bool,
    pub eof_generation: u64,
}

impl Default for CinemaPlayerState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            session: None,
            media_domain: None,
            series_title: String::new(),
            episode_subtitle: String::new(),
            next_episode: None,
            up_next_dismissed: false,
            hud_visible: true,
            cursor_hidden: false,
            last_activity: now,
            hover_timeline_seconds: None,
            scrubbing_timeline_seconds: None,
            dragging_volume: false,
            last_nonzero_volume: 100.0,
            timeline_bounds: Rc::new(Cell::new(None)),
            volume_bounds: Rc::new(Cell::new(None)),
            open_popover: None,
            tracks_tab: TracksTab::Subtitles,
            stats_open: false,
            auto_next: true,
            auto_skip_intro: false,
            auto_skip_outro: false,
            active_room: None,
            recovery_error: None,
            last_reported_at: now,
            last_auto_skipped_end: None,
            pending_click_gen: 0,
            eof_state: None,
            eof_handled: false,
            eof_generation: 0,
        }
    }
}

impl CinemaPlayerState {
    /// Record user interaction, reveal HUD immediately, and mark cursor visible.
    pub(crate) fn wake_hud(&mut self) {
        self.hud_visible = true;
        self.cursor_hidden = false;
        self.last_activity = Instant::now();
    }

    /// Seed `auto_skip_intro` and `auto_skip_outro` independently from profile preferences.
    pub(crate) fn seed_auto_skip_from_preferences(&mut self, prefs: Option<&PlaybackPreferences>) {
        if let Some(prefs) = prefs {
            self.auto_skip_intro = prefs.auto_skip_intro;
            self.auto_skip_outro = prefs.auto_skip_outro;
        } else {
            self.auto_skip_intro = false;
            self.auto_skip_outro = false;
        }
    }

    /// Reset per-episode playback guards (auto-skip memory, EOF state, scrub state).
    pub(crate) fn reset_for_episode(&mut self) {
        self.last_auto_skipped_end = None;
        self.up_next_dismissed = false;
        self.eof_state = None;
        self.eof_handled = false;
        self.eof_generation = self.eof_generation.wrapping_add(1);
        self.pending_click_gen = self.pending_click_gen.wrapping_add(1);
        self.hover_timeline_seconds = None;
        self.scrubbing_timeline_seconds = None;
        self.dragging_volume = false;
        self.cursor_hidden = false;
    }

    /// Clear active EOF UI while transitioning to a replayed or next episode, keeping
    /// `eof_handled = true` until `start_video_session` loads the new stream so polling
    /// during async `ResolvePlayback` cannot re-trigger EOF from a stale ended state.
    pub(crate) fn prepare_for_pending_episode(&mut self) {
        self.reset_for_episode();
        self.eof_handled = true;
    }

    /// Cancel any pending delayed single-click stage pause/play toggle.
    pub(crate) fn cancel_pending_stage_click(&mut self) {
        self.pending_click_gen = self.pending_click_gen.wrapping_add(1);
    }

    /// Resolve a mouse-up over the timeline rail: only commits a seek if a timeline
    /// scrub actually started on mouse-down (never seeks on unrelated releases such as
    /// releasing a volume drag over the timeline).
    pub(crate) fn finish_timeline_release(&mut self, release_seconds: f64) -> Option<f64> {
        if self.scrubbing_timeline_seconds.is_some() {
            self.scrubbing_timeline_seconds = Some(release_seconds);
            Some(release_seconds)
        } else {
            None
        }
    }

    /// Commit an active timeline scrub and clear any lingering hover preview so
    /// releasing a drag off the timeline rail never blocks HUD/cursor auto-hide.
    pub(crate) fn finish_scrub_commit(&mut self) -> Option<f64> {
        let target = self.scrubbing_timeline_seconds.take()?;
        self.hover_timeline_seconds = None;
        Some(target)
    }

    /// Record the latest audible volume level (`> 0%`) so unmuting from `0%` restores sound.
    pub(crate) fn record_audible_volume(&mut self, volume: f64) {
        if volume.is_finite() && volume > 0.0 {
            self.last_nonzero_volume = volume.clamp(1.0, 100.0);
        }
    }

    /// Return the audible volume to restore when unmuting from `0%` (`last_nonzero_volume` or `50%`).
    pub(crate) fn audible_restore_volume(&self) -> f64 {
        if self.last_nonzero_volume.is_finite() && self.last_nonzero_volume > 0.0 {
            self.last_nonzero_volume.clamp(1.0, 100.0)
        } else {
            50.0
        }
    }

    /// True while HUD must remain open regardless of inactivity timer.
    pub(crate) fn should_hold_hud_open(
        &self,
        paused: bool,
        buffering: bool,
        external_modal_open: bool,
    ) -> bool {
        paused
            || buffering
            || external_modal_open
            || self.open_popover.is_some()
            || self.hover_timeline_seconds.is_some()
            || self.scrubbing_timeline_seconds.is_some()
            || self.dragging_volume
            || self.eof_state.is_some()
            || self.recovery_error.is_some()
    }

    /// Effective HUD visibility combining timer state and active hold conditions.
    pub(crate) fn effective_hud_visible(
        &self,
        paused: bool,
        buffering: bool,
        external_modal_open: bool,
    ) -> bool {
        self.hud_visible || self.should_hold_hud_open(paused, buffering, external_modal_open)
    }

    /// Evaluate the `2.8s` auto-hide timer while playing and no hold condition is active.
    pub(crate) fn update_auto_hide(
        &mut self,
        paused: bool,
        buffering: bool,
        external_modal_open: bool,
    ) -> bool {
        if self.should_hold_hud_open(paused, buffering, external_modal_open) {
            let changed = !self.hud_visible || self.cursor_hidden;
            self.hud_visible = true;
            self.cursor_hidden = false;
            return changed;
        }
        if self.hud_visible
            && self.last_activity.elapsed() >= Duration::from_millis(PLAYER_HUD_AUTO_HIDE_MS)
        {
            self.hud_visible = false;
            return true;
        }
        false
    }

    /// True when the mouse cursor should be hidden over the active Cinema Player stage.
    pub(crate) fn should_hide_cursor(
        &self,
        paused: bool,
        buffering: bool,
        external_modal_open: bool,
    ) -> bool {
        !self.effective_hud_visible(paused, buffering, external_modal_open)
    }

    /// Disambiguate single-click (play/pause) from double-click (toggle fullscreen).
    pub(crate) fn register_stage_click(
        &mut self,
        click_count: usize,
        selector_open: bool,
    ) -> StageClickAction {
        if selector_open || self.eof_state.is_some() || self.recovery_error.is_some() {
            return StageClickAction::Ignored;
        }
        if self.open_popover.is_some() {
            self.open_popover = None;
            self.pending_click_gen = self.pending_click_gen.wrapping_add(1);
            self.wake_hud();
            return StageClickAction::DismissPopover;
        }
        self.pending_click_gen = self.pending_click_gen.wrapping_add(1);
        self.wake_hud();
        if click_count >= 2 {
            StageClickAction::ToggleFullscreen
        } else {
            StageClickAction::ScheduleTogglePause(self.pending_click_gen)
        }
    }

    /// Confirm whether a delayed single-click toggle-pause is still current (not superseded by double-click).
    pub(crate) fn take_pending_toggle_pause(&mut self, generation: u64) -> bool {
        if self.pending_click_gen == generation
            && self.open_popover.is_none()
            && self.eof_state.is_none()
            && self.recovery_error.is_none()
        {
            self.pending_click_gen = self.pending_click_gen.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Transition into `AutoNextCountdown` or `ReplayPrompt` on playback EOF.
    ///
    /// Returns `Some(generation)` when a 1-second auto-next countdown loop should start.
    pub(crate) fn handle_eof(&mut self) -> Option<u64> {
        self.eof_handled = true;
        self.open_popover = None;
        self.hover_timeline_seconds = None;
        self.scrubbing_timeline_seconds = None;
        self.dragging_volume = false;
        self.wake_hud();
        self.eof_generation = self.eof_generation.wrapping_add(1);
        let generation = self.eof_generation;
        if self.auto_next
            && self.next_episode.is_some()
            && !self.up_next_dismissed
            && self.active_room.is_none()
        {
            self.eof_state = Some(PlaybackEofState::AutoNextCountdown {
                remaining_secs: AUTO_NEXT_COUNTDOWN_SECS,
                generation,
            });
            Some(generation)
        } else {
            self.eof_state = Some(PlaybackEofState::ReplayPrompt);
            None
        }
    }

    /// Advance the auto-next countdown by one second. Returns `true` when it reaches zero.
    pub(crate) fn tick_auto_next(&mut self, generation: u64) -> bool {
        let Some(PlaybackEofState::AutoNextCountdown {
            remaining_secs,
            generation: active_gen,
        }) = &mut self.eof_state
        else {
            return false;
        };
        if *active_gen != generation {
            return false;
        }
        if *remaining_secs <= 1 {
            self.eof_state = None;
            true
        } else {
            *remaining_secs -= 1;
            false
        }
    }

    /// Cancel an active auto-next countdown and fall back to the Replay prompt.
    pub(crate) fn cancel_auto_next(&mut self) {
        self.eof_generation = self.eof_generation.wrapping_add(1);
        self.up_next_dismissed = true;
        self.eof_state = Some(PlaybackEofState::ReplayPrompt);
        self.wake_hud();
    }

    /// Return the currently active skip segment (`Skip Intro` / `Skip Outro`), if any.
    pub(crate) fn active_skip(&self, position_seconds: f64) -> Option<SkipSegmentTrigger> {
        self.session
            .as_ref()
            .and_then(|s| s.active_skip_segment(position_seconds))
    }

    /// True when the `Up Next` card should appear (final 30s or active Outro, not dismissed).
    pub(crate) fn should_show_up_next(&self, position: f64, duration: f64) -> bool {
        if self.up_next_dismissed
            || self.eof_state.is_some()
            || self.next_episode.is_none()
            || !duration.is_finite()
            || duration <= 30.0
        {
            return false;
        }
        let near_end = (duration - position) <= 30.0;
        let in_outro = self
            .active_skip(position)
            .is_some_and(|s| s.label.contains("Outro") || s.label.contains("Credits"));
        near_end || in_outro
    }
}
