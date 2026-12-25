//! `RootView` render wiring for the immersive zero-copy GPUI Cinema Player stage.

#![forbid(unsafe_code)]

use gpui::{
    AnyElement, ClickEvent, Context, MouseButton, MouseMoveEvent, MouseUpEvent, Window, div,
    gpu_canvas, prelude::*, px,
};
use suyori_contracts::suyori::api::v1::PlaybackFailureReason;

use super::root_view::RootView;
use crate::ui::components::action_pill::{icon_button, primary_pill, secondary_pill};
use crate::ui::icons::IconName;
use crate::ui::player::cinema_player::{STAGE_DOUBLE_CLICK_DELAY, StageClickAction};
use crate::ui::player::eof_overlay::{render_buffering_pill, render_recovery_overlay};
use crate::ui::player::hud_controls::{render_skip_segment_pill, render_up_next_card};
use crate::ui::player::popovers::{render_stats_for_nerds, stats_close_btn};
use crate::ui::player::timeline::{timeline_seconds_from_x, volume_from_bounds_x};
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(super) fn render_player_screen(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let player_handle = self.video_player.clone();
        let paint_error = self.paint_error.clone();
        let win_w = f32::from(window.bounds().size.width);
        let is_fullscreen = window.is_fullscreen();

        let (mpv_state, transport, adapter) = {
            let vp = self.video_player.borrow();
            (vp.state.clone(), vp.transport(), vp.adapter_name())
        };

        let position = mpv_state.position.unwrap_or(0.0);
        let duration = mpv_state.duration.unwrap_or(0.0);
        let paused = mpv_state.paused;
        let buffering = mpv_state.buffering;
        let modal_open = self.selector.open || self.settings_open;
        let hud_visible = self
            .player_state
            .effective_hud_visible(paused, buffering, modal_open);

        // Layer 0: Full-bleed edge-to-edge zero-copy GPU video canvas.
        let video_layer = gpu_canvas(move |gpu| {
            let mut vp = player_handle.borrow_mut();
            if let Err(err) = vp.paint(gpu) {
                let mut slot = paint_error.borrow_mut();
                if slot.is_none() {
                    *slot = Some(err);
                }
            }
        })
        .size_full();

        // Dedicated sibling video click layer behind HUD controls with double-click fullscreen
        // disambiguated cleanly from single-click play/pause.
        let video_click_layer = div()
            .id("player-video-click-layer")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                match this
                    .player_state
                    .register_stage_click(ev.click_count(), this.selector.open)
                {
                    StageClickAction::Ignored => {}
                    StageClickAction::DismissPopover => {
                        this.blur_all_fields();
                        this.schedule_hud_autohide_check(cx);
                        cx.notify();
                    }
                    StageClickAction::ToggleFullscreen => {
                        window.toggle_fullscreen();
                        this.schedule_hud_autohide_check(cx);
                        cx.notify();
                    }
                    StageClickAction::ScheduleTogglePause(generation) => {
                        this.schedule_hud_autohide_check(cx);
                        cx.spawn(async move |entity, cx| {
                            cx.background_executor()
                                .timer(STAGE_DOUBLE_CLICK_DELAY)
                                .await;
                            let _ = entity.update(cx, |view, cx| {
                                if view.player_state.take_pending_toggle_pause(generation) {
                                    let _ = view.video_player.borrow().toggle_pause();
                                    view.player_state.wake_hud();
                                    view.schedule_hud_autohide_check(cx);
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                        cx.notify();
                    }
                }
            }));

        let mut stage = div()
            .id("cinema-player-stage")
            .flex_1()
            .w_full()
            .relative()
            .bg(gpui::rgb(0x0000_0000))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let was_hidden = !this.player_state.hud_visible || this.player_state.cursor_hidden;
                let left_held = ev.pressed_button == Some(MouseButton::Left);

                if this.player_state.scrubbing_timeline_seconds.is_some() {
                    if !left_held {
                        this.commit_active_player_drag(cx);
                        return;
                    }
                    let dur = this.video_player.borrow().state.duration.unwrap_or(0.0);
                    if let Some(bounds) = this.player_state.timeline_bounds.get()
                        && let Some(target) =
                            timeline_seconds_from_x(f32::from(ev.position.x), bounds, dur)
                    {
                        this.player_state.scrubbing_timeline_seconds = Some(target);
                        this.player_state.hover_timeline_seconds = Some(target);
                        this.player_state.wake_hud();
                        cx.notify();
                    }
                    return;
                }

                if this.player_state.dragging_volume {
                    if !left_held {
                        this.commit_active_player_drag(cx);
                        return;
                    }
                    if let Some(bounds) = this.player_state.volume_bounds.get()
                        && let Some(pct) = volume_from_bounds_x(f32::from(ev.position.x), bounds)
                    {
                        let vp = this.video_player.borrow();
                        if vp.state.muted && pct > 0.0 {
                            let _ = vp.toggle_mute();
                        }
                        let _ = vp.set_volume(pct);
                        drop(vp);
                        this.player_state.record_audible_volume(pct);
                        this.player_state.wake_hud();
                        cx.notify();
                    }
                    return;
                }

                this.player_state.wake_hud();
                this.schedule_hud_autohide_check(cx);
                if was_hidden {
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.commit_active_player_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.commit_active_player_drag(cx);
                }),
            )
            .child(video_layer)
            .child(video_click_layer);

        // Layer 1: Non-blocking centered buffering pill rendered BEFORE HUD bars & popovers
        // and bounded clear of top/bottom HUD zones so it never intercepts interactions.
        if buffering && self.player_state.eof_state.is_none() {
            stage = stage.child(render_buffering_pill());
        }

        // Layer 2: Auto-hiding top + bottom HUD bars (suppressed behind blocking EOF/recovery
        // scrims so no dead ghosted chrome lingers beneath modal completion cards).
        let blocking_overlay_open =
            self.player_state.eof_state.is_some() || self.player_state.recovery_error.is_some();
        if hud_visible && !blocking_overlay_open {
            let (top_bar, bottom_bar) =
                self.render_player_hud_bars(win_w, is_fullscreen, &mpv_state, cx);
            stage = stage.child(top_bar).child(bottom_bar);
        }

        // Layer 3: Contextual overlays (Skip Intro/Outro pill, Up Next card).
        if self.player_state.open_popover.is_none()
            && self.player_state.eof_state.is_none()
            && let Some(skip) = self.player_state.active_skip(position)
            && !self.player_state.should_show_up_next(position, duration)
        {
            let target_end = skip.end_seconds;
            stage = stage.child(render_skip_segment_pill(&skip.label, hud_visible).on_click(
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let _ = this.video_player.borrow().seek_exact(target_end);
                    cx.notify();
                }),
            ));
        }

        if self.player_state.open_popover.is_none()
            && self.player_state.should_show_up_next(position, duration)
            && let Some(next) = self.player_state.next_episode.clone()
        {
            let next_play = next.clone();
            let play_now = primary_pill("upnext-play", "Play Now", Some(IconName::Play))
                .h(px(34.0))
                .w_full()
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.advance_to_next_episode(next_play.clone(), cx);
                }))
                .into_any_element();
            let dismiss = icon_button("upnext-dismiss", IconName::X, 26.0, false)
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.up_next_dismissed = true;
                    cx.notify();
                }))
                .into_any_element();
            stage = stage.child(render_up_next_card(
                &next.code_label,
                &next.title,
                next.still_url.as_deref(),
                &self.image_cache,
                hud_visible,
                play_now,
                dismiss,
            ));
        }

        // Layer 4a: EOF auto-next countdown or Replay overlay.
        if let Some(eof) = self.player_state.eof_state.clone() {
            stage = stage.child(self.render_player_eof_overlay(eof, cx));
        }

        // Layer 4b: Floating Settings / Tracks / Watch Together popovers.
        if let Some(pop) = self.player_state.open_popover {
            stage = stage.child(self.render_active_player_popover(pop, &mpv_state, cx));
        }

        // Layer 5: Secondary "Stats for Nerds" diagnostics overlay (HIDDEN BY DEFAULT).
        if self.player_state.stats_open {
            let session_id = self
                .player_state
                .session
                .as_ref()
                .map(|s| s.playback_session_id.as_str())
                .unwrap_or("local");
            let trace = self
                .player_state
                .session
                .as_ref()
                .and_then(|s| s.resolved.trace.as_option());
            let close_btn = stats_close_btn()
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.stats_open = false;
                    cx.notify();
                }))
                .into_any_element();
            stage = stage.child(render_stats_for_nerds(
                &mpv_state, transport, &adapter, session_id, trace, close_btn,
            ));
        }

        // Failover exhausted recovery overlay.
        if let Some(err_msg) = self.player_state.recovery_error.clone() {
            let choose = primary_pill("rec-versions", "Choose Version", Some(IconName::Layers))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.open_in_player_versions(cx);
                }))
                .into_any_element();
            let retry = secondary_pill("rec-retry", "Retry", Some(IconName::RefreshCw))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.recovery_error = None;
                    let cont = this.video_player.borrow().state.active_continuation();
                    this.send(WorkerRequest::Failover {
                        reason: PlaybackFailureReason::Transport,
                        continuation: Some(cont),
                    });
                    cx.notify();
                }))
                .into_any_element();
            let back = secondary_pill("rec-back", "Back", None)
                .on_click(cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.exit_player(window, cx);
                }))
                .into_any_element();
            stage = stage.child(render_recovery_overlay(&err_msg, choose, retry, back));
        }

        stage.into_any_element()
    }
}
