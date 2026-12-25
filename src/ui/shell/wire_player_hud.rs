//! `RootView` render wiring for the Cinema Player auto-hiding top and bottom HUD bars.

#![forbid(unsafe_code)]

use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, MouseUpEvent, canvas, div, prelude::*, px,
};

use super::root_view::RootView;
use crate::ui::icons::IconName;
use crate::ui::player::hud_controls::{
    hud_icon_btn, render_player_bottom_bar, render_player_top_bar, watch_together_status_pill,
};
use crate::ui::player::popovers::PlayerPopover;
use crate::ui::player::timeline::{render_player_timeline, volume_from_bounds_x};
use crate::ui::theme::{RADIUS_FULL, THEME};
use crate::video::MpvState;

impl RootView {
    pub(super) fn render_player_hud_bars(
        &mut self,
        win_w: f32,
        is_fullscreen: bool,
        mpv_state: &MpvState,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let position = mpv_state.position.unwrap_or(0.0);
        let duration = mpv_state.duration.unwrap_or(0.0);
        let display_position = self
            .player_state
            .scrubbing_timeline_seconds
            .unwrap_or(position);
        let paused = mpv_state.paused;

        let back_btn = hud_icon_btn("player-back", IconName::ArrowLeft, 20.0, false)
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.exit_player(window, cx);
            }))
            .into_any_element();

        let wt_pill = self.player_state.active_room.as_ref().map(|room| {
            let count = room.participant_profile_ids.len().max(1);
            watch_together_status_pill(count)
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.blur_all_fields();
                    this.player_state.open_popover =
                        if this.player_state.open_popover == Some(PlayerPopover::WatchTogether) {
                            None
                        } else {
                            Some(PlayerPopover::WatchTogether)
                        };
                    this.player_state.wake_hud();
                    if this.player_state.open_popover.is_none() {
                        this.schedule_hud_autohide_check(cx);
                    }
                    cx.notify();
                }))
                .into_any_element()
        });

        let top_bar = render_player_top_bar(
            &self.player_state.series_title,
            &self.player_state.episode_subtitle,
            back_btn,
            wt_pill,
        )
        .into_any_element();

        let (segments, chapters, trickplay) = self
            .player_state
            .session
            .as_ref()
            .map(|s| {
                (
                    s.resolved.segments.as_slice(),
                    s.resolved.chapters.as_slice(),
                    s.resolved.trickplay.as_option(),
                )
            })
            .unwrap_or((&[], &[], None));

        let view_start = cx.entity().downgrade();
        let view_commit = cx.entity().downgrade();
        let view_hover = cx.entity().downgrade();
        let timeline = render_player_timeline(
            position,
            duration,
            mpv_state.cache_duration,
            (win_w - 48.0).max(240.0),
            self.player_state.hover_timeline_seconds,
            self.player_state.scrubbing_timeline_seconds,
            self.player_state.timeline_bounds.clone(),
            segments,
            chapters,
            trickplay,
            &self.image_cache,
            move |target, _, cx| {
                if let Some(ent) = view_start.upgrade() {
                    ent.update(cx, |this, cx| {
                        this.player_state.scrubbing_timeline_seconds = Some(target);
                        this.player_state.hover_timeline_seconds = Some(target);
                        this.player_state.wake_hud();
                        cx.notify();
                    });
                }
            },
            move |target, _, cx| {
                if let Some(ent) = view_commit.upgrade() {
                    ent.update(cx, |this, cx| {
                        this.player_state.scrubbing_timeline_seconds = Some(target);
                        this.commit_active_player_drag(cx);
                    });
                }
            },
            move |hover, _, cx| {
                if let Some(ent) = view_hover.upgrade() {
                    ent.update(cx, |this, cx| {
                        if this.player_state.scrubbing_timeline_seconds.is_some() {
                            return;
                        }
                        this.player_state.hover_timeline_seconds = hover;
                        if hover.is_some() {
                            this.player_state.wake_hud();
                        } else {
                            this.schedule_hud_autohide_check(cx);
                        }
                        cx.notify();
                    });
                }
            },
        )
        .into_any_element();

        let play_btn = hud_icon_btn(
            "player-play-pause",
            if paused || self.player_state.eof_state.is_some() {
                IconName::Play
            } else {
                IconName::Pause
            },
            22.0,
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            if this.player_state.eof_state.is_some() {
                this.replay_current_episode(cx);
                return;
            }
            let _ = this.video_player.borrow().toggle_pause();
            this.player_state.wake_hud();
            this.schedule_hud_autohide_check(cx);
            cx.notify();
        }))
        .into_any_element();

        let back10_btn = hud_icon_btn("player-back-10", IconName::RotateCcw, 19.0, false)
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                let dur = this.video_player.borrow().state.duration.unwrap_or(0.0);
                if dur.is_finite() && dur > 0.0 {
                    let _ = this.video_player.borrow().seek_relative(-10.0);
                }
                this.player_state.wake_hud();
                this.schedule_hud_autohide_check(cx);
                cx.notify();
            }))
            .into_any_element();

        let fwd10_btn = hud_icon_btn("player-fwd-10", IconName::RotateCw, 19.0, false)
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                let dur = this.video_player.borrow().state.duration.unwrap_or(0.0);
                if dur.is_finite() && dur > 0.0 {
                    let _ = this.video_player.borrow().seek_relative(10.0);
                }
                this.player_state.wake_hud();
                this.schedule_hud_autohide_check(cx);
                cx.notify();
            }))
            .into_any_element();

        let next_ep_btn = self.player_state.next_episode.clone().map(|next| {
            hud_icon_btn("player-next-ep", IconName::SkipForward, 19.0, false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.advance_to_next_episode(next.clone(), cx);
                }))
                .into_any_element()
        });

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
        let volume_control = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                hud_icon_btn(
                    "player-mute",
                    if mpv_state.muted || mpv_state.volume <= 0.0 {
                        IconName::VolumeX
                    } else {
                        IconName::Volume2
                    },
                    19.0,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let _ = this.video_player.borrow().toggle_mute();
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
                                if vp.state.muted && pct > 0.0 {
                                    let _ = vp.toggle_mute();
                                }
                                let _ = vp.set_volume(pct);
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
            .into_any_element();

        let versions_btn = hud_icon_btn(
            "player-versions",
            IconName::Layers,
            19.0,
            self.selector.open,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.open_in_player_versions(cx);
        }))
        .into_any_element();

        let toggle_popover = |this: &mut Self, target: PlayerPopover, cx: &mut Context<Self>| {
            this.blur_all_fields();
            this.player_state.open_popover = if this.player_state.open_popover == Some(target) {
                None
            } else {
                Some(target)
            };
            this.player_state.wake_hud();
            if this.player_state.open_popover.is_none() {
                this.schedule_hud_autohide_check(cx);
            }
            cx.notify();
        };

        let tracks_btn = hud_icon_btn(
            "player-tracks",
            IconName::Subtitles,
            19.0,
            self.player_state.open_popover == Some(PlayerPopover::Tracks),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            toggle_popover(this, PlayerPopover::Tracks, cx);
        }))
        .into_any_element();

        let wt_btn = hud_icon_btn(
            "player-wt",
            IconName::Users,
            19.0,
            self.player_state.open_popover == Some(PlayerPopover::WatchTogether),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            toggle_popover(this, PlayerPopover::WatchTogether, cx);
        }))
        .into_any_element();

        let settings_btn = hud_icon_btn(
            "player-settings",
            IconName::Settings,
            19.0,
            self.player_state.open_popover == Some(PlayerPopover::Settings),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            toggle_popover(this, PlayerPopover::Settings, cx);
        }))
        .into_any_element();

        let fullscreen_btn = hud_icon_btn(
            "player-fullscreen",
            if is_fullscreen {
                IconName::Minimize
            } else {
                IconName::Maximize
            },
            19.0,
            false,
        )
        .on_click(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            window.toggle_fullscreen();
            this.player_state.wake_hud();
            this.schedule_hud_autohide_check(cx);
            cx.notify();
        }))
        .into_any_element();

        let bottom_bar = render_player_bottom_bar(
            timeline,
            play_btn,
            back10_btn,
            fwd10_btn,
            next_ep_btn,
            volume_control,
            display_position,
            duration,
            versions_btn,
            tracks_btn,
            wt_btn,
            settings_btn,
            fullscreen_btn,
        )
        .into_any_element();
        (top_bar, bottom_bar)
    }
}
