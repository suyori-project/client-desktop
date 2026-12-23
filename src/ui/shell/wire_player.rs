//! `RootView` render wiring & hotkey dispatch for the immersive zero-copy GPUI Cinema Player.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{AnyElement, Context, MouseMoveEvent, Window, div, gpu_canvas, prelude::*, px};
use suyori_contracts::suyori::api::v1::PlaybackFailureReason;

use super::root_view::RootView;
use crate::ui::components::action_pill::{icon_button, primary_pill, secondary_pill};
use crate::ui::icons::IconName;
use crate::ui::player::cinema_player::{
    PlayerHotkey, render_buffering_pill, render_recovery_overlay,
};
use crate::ui::player::hud_controls::{render_skip_segment_pill, render_up_next_card};
use crate::ui::player::popovers::{render_stats_for_nerds, stats_close_btn};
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
                let _ = self.video_player.borrow().toggle_pause();
            }
            PlayerHotkey::SeekDelta(delta) => {
                let _ = self.video_player.borrow().seek_relative(f64::from(delta));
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
        let hud_visible = self.player_state.hud_visible
            || paused
            || self.player_state.open_popover.is_some()
            || self.selector.open;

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

        // Dedicated sibling video click layer behind HUD controls so clicks on HUD buttons,
        // timeline, or popovers never bubble into toggle-pause or dismiss popovers prematurely.
        let video_click_layer = div()
            .id("player-video-click-layer")
            .absolute()
            .inset_0()
            .on_click(cx.listener(|this, _, _, cx| {
                if this.selector.open {
                    return;
                }
                if this.player_state.open_popover.is_some() {
                    this.blur_all_fields();
                    this.player_state.open_popover = None;
                    this.player_state.wake_hud();
                    this.schedule_hud_autohide_check(cx);
                    cx.notify();
                    return;
                }
                let _ = this.video_player.borrow().toggle_pause();
                this.player_state.wake_hud();
                this.schedule_hud_autohide_check(cx);
                cx.notify();
            }));

        let mut stage = div()
            .id("cinema-player-stage")
            .flex_1()
            .w_full()
            .relative()
            .bg(gpui::rgb(0x0000_0000))
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                let was_hidden = !this.player_state.hud_visible;
                this.player_state.wake_hud();
                this.schedule_hud_autohide_check(cx);
                if was_hidden {
                    cx.notify();
                }
            }))
            .child(video_layer)
            .child(video_click_layer);

        // Layer 1 & 2 & 4: Auto-hiding top + bottom HUD bars.
        if hud_visible {
            let (top_bar, bottom_bar) =
                self.render_player_hud_bars(win_w, is_fullscreen, &mpv_state, cx);
            stage = stage.child(top_bar).child(bottom_bar);
        }

        // Layer 3: Contextual overlays (Skip Intro/Outro pill, Up Next card, Buffering).
        if self.player_state.open_popover.is_none()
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
                    this.send(WorkerRequest::ResolvePlayback {
                        media_id: next_play.canonical_media_id.clone(),
                        episode_id: Some(next_play.canonical_episode_id.clone()),
                        preferred_option_id: None,
                        acquire_uncached: false,
                        start_seconds: None,
                    });
                    cx.notify();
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

        if mpv_state.buffering {
            stage = stage.child(render_buffering_pill());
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
