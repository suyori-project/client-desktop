//! Cinema Player hotkey dispatch, in-player version switcher, drag commit, and EOF overlay wiring.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, MouseUpEvent, Window, canvas, div,
    prelude::*, px,
};

use super::keyboard::PlayerHotkey;
use super::root_view::RootView;
use crate::ui::components::action_pill::{primary_pill, secondary_pill};
use crate::ui::icons::IconName;
use crate::ui::player::cinema_player::PlaybackEofState;
use crate::ui::player::eof_overlay::{
    render_auto_next_countdown_overlay, render_replay_prompt_overlay,
};
use crate::ui::player::hud_controls::hud_icon_btn;
use crate::ui::player::stream_selector::StreamSelectorState;
use crate::ui::player::timeline::volume_from_bounds_x;
use crate::ui::stability::DeferredLoad;
use crate::ui::theme::{RADIUS_FULL, THEME};
use crate::ui::worker::WorkerRequest;
use crate::video::MpvState;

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
                self.player_state.cancel_pending_stage_click();
                if self.player_state.eof_state.is_some() {
                    self.replay_current_episode(cx);
                    return;
                }
                let _ = self.video_player.borrow().toggle_pause();
            }
            PlayerHotkey::SeekDelta(delta) => {
                if self.player_state.eof_state.is_some() {
                    return;
                }
                let dur = self.video_player.borrow().state.duration.unwrap_or(0.0);
                if dur.is_finite() && dur > 0.0 {
                    let _ = self.video_player.borrow().seek_relative(f64::from(delta));
                }
            }
            PlayerHotkey::VolumeDelta(delta) => {
                let vp = self.video_player.borrow();
                let next = (vp.state.volume + f64::from(delta)).clamp(0.0, 100.0);
                if delta > 0 && vp.state.muted {
                    let _ = vp.set_muted(false);
                }
                let _ = vp.set_volume(next);
                drop(vp);
                self.player_state.record_audible_volume(next);
            }
            PlayerHotkey::ToggleMute => {
                self.toggle_player_mute();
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

    pub(super) fn toggle_player_mute(&mut self) {
        let vp = self.video_player.borrow();
        let (muted, vol) = (vp.state.muted, vp.state.volume);
        if muted || vol <= 0.0 {
            let _ = vp.set_muted(false);
            if vol <= 0.0 {
                let _ = vp.set_volume(self.player_state.audible_restore_volume());
            }
        } else {
            let _ = vp.set_muted(true);
            drop(vp);
            self.player_state.record_audible_volume(vol);
        }
    }

    pub(super) fn commit_active_player_drag(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(target) = self.player_state.finish_scrub_commit() {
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

    pub(super) fn render_player_volume_control(
        &self,
        mpv_state: &MpvState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let vol_bounds_slot = self.player_state.volume_bounds.clone();
        let vol_bar_w = vol_bounds_slot
            .get()
            .map(|b| f32::from(b.size.width))
            .filter(|&w| w.is_finite() && w > 1.0)
            .unwrap_or(76.0);
        let vol_ratio = if mpv_state.muted {
            0.0
        } else {
            (mpv_state.volume / 100.0).clamp(0.0, 1.0) as f32
        };
        let vol_thumb_x = (vol_bar_w * vol_ratio - 5.0).clamp(0.0, (vol_bar_w - 10.0).max(0.0));
        let dragging_vol = self.player_state.dragging_volume;
        let is_muted = mpv_state.muted || mpv_state.volume <= 0.0;
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                hud_icon_btn(
                    "player-mute",
                    if is_muted {
                        IconName::VolumeX
                    } else {
                        IconName::Volume2
                    },
                    19.0,
                    false,
                    if is_muted { "Unmute (M)" } else { "Mute (M)" },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_player_mute();
                    this.player_state.wake_hud();
                    this.schedule_hud_autohide_check(cx);
                    cx.notify();
                })),
            )
            .child(
                div()
                    .id("player-volume-bar")
                    .w(px(76.0))
                    .h(px(18.0))
                    .relative()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.player_state.dragging_volume = true;
                            if let Some(bounds) = this.player_state.volume_bounds.get()
                                && let Some(pct) =
                                    volume_from_bounds_x(f32::from(ev.position.x), bounds)
                            {
                                let vp = this.video_player.borrow();
                                if pct > 0.0 {
                                    let _ = vp.set_muted(false);
                                }
                                let _ = vp.set_volume(pct);
                                drop(vp);
                                this.player_state.record_audible_volume(pct);
                            }
                            this.player_state.wake_hud();
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _, cx| {
                            cx.stop_propagation();
                            this.commit_active_player_drag(cx);
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                vol_bounds_slot.set(Some(bounds));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(if dragging_vol { 6.0 } else { 4.0 }))
                            .rounded(RADIUS_FULL)
                            .bg(THEME.player_progress_track)
                            .child(
                                div()
                                    .h_full()
                                    .w(px(vol_bar_w * vol_ratio))
                                    .rounded(RADIUS_FULL)
                                    .bg(THEME.text_primary),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(vol_thumb_x))
                            .top(px(4.0))
                            .w(px(10.0))
                            .h(px(10.0))
                            .rounded(RADIUS_FULL)
                            .bg(THEME.text_primary),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_player_eof_overlay(
        &self,
        eof: PlaybackEofState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match (eof, self.player_state.next_episode.clone()) {
            (PlaybackEofState::AutoNextCountdown { remaining_secs, .. }, Some(next)) => {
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
            (_, next_ep) => {
                let mk_replay = |primary: bool| {
                    let pill = if primary {
                        primary_pill("eof-replay", "Replay", Some(IconName::RotateCcw))
                    } else {
                        secondary_pill("eof-replay", "Replay", Some(IconName::RotateCcw))
                    };
                    pill.on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.replay_current_episode(cx);
                    }))
                    .into_any_element()
                };
                let (primary_btn, secondary_btn) = if let Some(next) = next_ep {
                    let label = if next.code_label.trim().is_empty() {
                        "Next Episode".to_owned()
                    } else {
                        format!("Next: {}", next.code_label)
                    };
                    let next_primary = primary_pill("eof-next", label, Some(IconName::SkipForward))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.advance_to_next_episode(next.clone(), cx);
                        }))
                        .into_any_element();
                    (next_primary, Some(mk_replay(false)))
                } else {
                    (mk_replay(true), None)
                };
                let back = secondary_pill("eof-back", "Back", Some(IconName::ArrowLeft))
                    .on_click(cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.exit_player(window, cx);
                    }))
                    .into_any_element();
                render_replay_prompt_overlay(
                    &self.player_state.series_title,
                    &self.player_state.episode_subtitle,
                    primary_btn,
                    secondary_btn,
                    back,
                )
                .into_any_element()
            }
        }
    }
}
