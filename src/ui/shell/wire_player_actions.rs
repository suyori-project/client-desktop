//! Cinema Player hotkey dispatch, in-player version switcher, drag commit, and EOF overlay wiring.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{AnyElement, Context, Window, div, prelude::*};

use super::root_view::RootView;
use crate::ui::components::action_pill::{primary_pill, secondary_pill};
use crate::ui::icons::IconName;
use crate::ui::player::cinema_player::{PlaybackEofState, PlayerHotkey};
use crate::ui::player::eof_overlay::{
    render_auto_next_countdown_overlay, render_replay_prompt_overlay,
};
use crate::ui::player::stream_selector::StreamSelectorState;
use crate::ui::stability::DeferredLoad;
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(super) fn dispatch_player_hotkey(
        &mut self,
        hotkey: PlayerHotkey,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.player_state.wake_hud();
        if self.selector.open {
            if hotkey == PlayerHotkey::EscapeLayer {
                self.selector.open = false;
                self.schedule_hud_autohide_check(cx);
                cx.notify();
            }
            return;
        }
        match hotkey {
            PlayerHotkey::TogglePause => {
                if self.player_state.eof_state.is_some() {
                    self.replay_current_episode(cx);
                    return;
                }
                let _ = self.video_player.borrow().toggle_pause();
            }
            PlayerHotkey::SeekDelta(delta) => {
                let dur = self.video_player.borrow().state.duration.unwrap_or(0.0);
                if dur.is_finite() && dur > 0.0 {
                    let _ = self.video_player.borrow().seek_relative(f64::from(delta));
                }
            }
            PlayerHotkey::VolumeDelta(delta) => {
                let vp = self.video_player.borrow();
                let next = (vp.state.volume + f64::from(delta)).clamp(0.0, 100.0);
                let _ = vp.set_volume(next);
            }
            PlayerHotkey::ToggleMute => {
                let _ = self.video_player.borrow().toggle_mute();
            }
            PlayerHotkey::ToggleFullscreen => {
                window.toggle_fullscreen();
            }
            PlayerHotkey::ToggleSubtitles => {
                let _ = self.video_player.borrow().toggle_subtitles();
            }
            PlayerHotkey::SkipSegment => {
                let pos = self.video_player.borrow().state.position.unwrap_or(0.0);
                if let Some(seg) = self.player_state.active_skip(pos) {
                    let _ = self.video_player.borrow().seek_exact(seg.end_seconds);
                }
            }
            PlayerHotkey::ToggleVersions => {
                self.open_in_player_versions(cx);
            }
            PlayerHotkey::ToggleStats => {
                self.player_state.stats_open = !self.player_state.stats_open;
            }
            PlayerHotkey::EscapeLayer => {
                self.blur_all_fields();
                if self.player_state.open_popover.is_some() {
                    self.player_state.open_popover = None;
                } else if self.player_state.stats_open {
                    self.player_state.stats_open = false;
                } else if window.is_fullscreen() {
                    window.toggle_fullscreen();
                } else {
                    self.exit_player(window, cx);
                    return;
                }
            }
        }
        self.schedule_hud_autohide_check(cx);
        cx.notify();
    }

    pub(super) fn open_in_player_versions(&mut self, cx: &mut Context<Self>) {
        self.blur_all_fields();
        if self.selector.open {
            self.selector.open = false;
            self.player_state.wake_hud();
            self.schedule_hud_autohide_check(cx);
            cx.notify();
            return;
        }
        let Some(sess) = self.player_state.session.clone() else {
            return;
        };
        let pos = self.video_player.borrow().state.position;
        let now = Instant::now();
        let mut load = DeferredLoad::default();
        let needs_fetch = sess.resolved.alternative_options.is_empty();
        let seq = if needs_fetch { load.begin(now) } else { 0 };
        self.selector = StreamSelectorState {
            open: true,
            opened_at: Some(now),
            canonical_media_id: sess.canonical_media_id.clone(),
            canonical_episode_id: sess.canonical_episode_id.clone(),
            title: self.player_state.series_title.clone(),
            subtitle: self.player_state.episode_subtitle.clone(),
            resume_seconds: pos.filter(|&p| p > 10.0),
            start_from_beginning: false,
            active_option_id: Some(sess.resolved.selected_option_id.clone()),
            options: sess.resolved.alternative_options.clone(),
            load,
            ..StreamSelectorState::default()
        };
        if needs_fetch {
            self.schedule_skeleton_reveal(cx);
            self.send(WorkerRequest::ListPlaybackOptions {
                media_id: sess.canonical_media_id,
                episode_id: sess.canonical_episode_id,
                bypass_cache: false,
                seq,
            });
        }
        cx.notify();
    }

    pub(super) fn commit_active_player_drag(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(target) = self.player_state.scrubbing_timeline_seconds.take() {
            let dur = self.video_player.borrow().state.duration.unwrap_or(0.0);
            if dur.is_finite() && dur > 0.0 {
                let _ = self
                    .video_player
                    .borrow()
                    .seek_exact(target.clamp(0.0, dur));
            }
            changed = true;
        }
        if self.player_state.dragging_volume {
            self.player_state.dragging_volume = false;
            changed = true;
        }
        if changed {
            self.player_state.wake_hud();
            self.schedule_hud_autohide_check(cx);
            cx.notify();
        }
    }

    pub(super) fn render_player_eof_overlay(
        &self,
        eof: PlaybackEofState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match eof {
            PlaybackEofState::AutoNextCountdown { remaining_secs, .. }
                if self.player_state.next_episode.is_some() =>
            {
                let Some(next) = self.player_state.next_episode.clone() else {
                    return div().into_any_element();
                };
                let next_play = next.clone();
                let play_now = primary_pill("eof-play-next", "Play Now", Some(IconName::Play))
                    .flex_1()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.advance_to_next_episode(next_play.clone(), cx);
                    }))
                    .into_any_element();
                let cancel = secondary_pill("eof-cancel-next", "Cancel", None)
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.player_state.cancel_auto_next();
                        cx.notify();
                    }))
                    .into_any_element();
                let replay = secondary_pill("eof-replay-btn", "Replay", Some(IconName::RotateCcw))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.replay_current_episode(cx);
                    }))
                    .into_any_element();
                render_auto_next_countdown_overlay(
                    &next.code_label,
                    &next.title,
                    next.still_url.as_deref(),
                    remaining_secs,
                    &self.image_cache,
                    play_now,
                    cancel,
                    replay,
                )
                .into_any_element()
            }
            _ => {
                let replay = primary_pill("eof-replay", "Replay", Some(IconName::RotateCcw))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.replay_current_episode(cx);
                    }))
                    .into_any_element();
                let next_btn = self.player_state.next_episode.clone().map(|next| {
                    secondary_pill("eof-next", "Next Episode", Some(IconName::SkipForward))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.advance_to_next_episode(next.clone(), cx);
                        }))
                        .into_any_element()
                });
                let back = secondary_pill("eof-back", "Back", Some(IconName::ArrowLeft))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.exit_player(window, cx);
                    }))
                    .into_any_element();
                render_replay_prompt_overlay(
                    &self.player_state.series_title,
                    &self.player_state.episode_subtitle,
                    replay,
                    next_btn,
                    back,
                )
                .into_any_element()
            }
        }
    }
}
