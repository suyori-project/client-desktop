//! `RootView` render wiring for the Cinema Player auto-hiding top and bottom HUD bars.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Context, div, prelude::*, px};

use super::root_view::RootView;
use crate::ui::icons::IconName;
use crate::ui::player::hud_controls::{
    hud_icon_btn, render_player_bottom_bar, render_player_top_bar, watch_together_status_pill,
};
use crate::ui::player::popovers::PlayerPopover;
use crate::ui::player::timeline::render_player_timeline;
use crate::ui::theme::{RADIUS_FULL, THEME};
use crate::ui::worker::WorkerRequest;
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
                    this.player_state.open_popover =
                        if this.player_state.open_popover == Some(PlayerPopover::WatchTogether) {
                            None
                        } else {
                            Some(PlayerPopover::WatchTogether)
                        };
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

        let view_seek = cx.entity().downgrade();
        let view_hover = cx.entity().downgrade();
        let timeline = render_player_timeline(
            position,
            duration,
            mpv_state.cache_duration,
            (win_w - 48.0).max(240.0),
            self.player_state.hover_timeline_seconds,
            segments,
            chapters,
            trickplay,
            &self.image_cache,
            move |target, _, cx| {
                if let Some(ent) = view_seek.upgrade() {
                    ent.update(cx, |this, cx| {
                        let _ = this.video_player.borrow().seek_exact(target);
                        this.player_state.wake_hud();
                        cx.notify();
                    });
                }
            },
            move |hover, _, cx| {
                if let Some(ent) = view_hover.upgrade() {
                    ent.update(cx, |this, cx| {
                        this.player_state.hover_timeline_seconds = hover;
                        this.player_state.wake_hud();
                        cx.notify();
                    });
                }
            },
        )
        .into_any_element();

        let play_btn = hud_icon_btn(
            "player-play-pause",
            if paused {
                IconName::Play
            } else {
                IconName::Pause
            },
            22.0,
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            let _ = this.video_player.borrow().toggle_pause();
            this.player_state.wake_hud();
            cx.notify();
        }))
        .into_any_element();

        let back10_btn = hud_icon_btn("player-back-10", IconName::RotateCcw, 19.0, false)
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                let _ = this.video_player.borrow().seek_relative(-10.0);
                this.player_state.wake_hud();
                cx.notify();
            }))
            .into_any_element();

        let fwd10_btn = hud_icon_btn("player-fwd-10", IconName::RotateCw, 19.0, false)
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                let _ = this.video_player.borrow().seek_relative(10.0);
                this.player_state.wake_hud();
                cx.notify();
            }))
            .into_any_element();

        let next_ep_btn = self.player_state.next_episode.clone().map(|next| {
            hud_icon_btn("player-next-ep", IconName::SkipForward, 19.0, false)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.send(WorkerRequest::ResolvePlayback {
                        media_id: next.canonical_media_id.clone(),
                        episode_id: Some(next.canonical_episode_id.clone()),
                        preferred_option_id: None,
                        acquire_uncached: false,
                        start_seconds: None,
                    });
                    cx.notify();
                }))
                .into_any_element()
        });

        let vol_ratio = if mpv_state.muted {
            0.0
        } else {
            (mpv_state.volume / 100.0).clamp(0.0, 1.0) as f32
        };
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
                    cx.notify();
                })),
            )
            .child(
                div()
                    .id("player-volume-bar")
                    .w(px(76.0))
                    .h(px(18.0))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        let vp = this.video_player.borrow();
                        let next = if vp.state.volume >= 95.0 { 50.0 } else { 100.0 };
                        let _ = vp.set_volume(next);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(RADIUS_FULL)
                            .bg(THEME.player_progress_track)
                            .child(
                                div()
                                    .h_full()
                                    .w(px(76.0 * vol_ratio))
                                    .rounded(RADIUS_FULL)
                                    .bg(THEME.text_primary),
                            ),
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

        let tracks_btn = hud_icon_btn(
            "player-tracks",
            IconName::Subtitles,
            19.0,
            self.player_state.open_popover == Some(PlayerPopover::Tracks),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.player_state.open_popover =
                if this.player_state.open_popover == Some(PlayerPopover::Tracks) {
                    None
                } else {
                    Some(PlayerPopover::Tracks)
                };
            cx.notify();
        }))
        .into_any_element();

        let wt_btn = hud_icon_btn(
            "player-wt",
            IconName::Users,
            19.0,
            self.player_state.open_popover == Some(PlayerPopover::WatchTogether),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.player_state.open_popover =
                if this.player_state.open_popover == Some(PlayerPopover::WatchTogether) {
                    None
                } else {
                    Some(PlayerPopover::WatchTogether)
                };
            cx.notify();
        }))
        .into_any_element();

        let settings_btn = hud_icon_btn(
            "player-settings",
            IconName::Settings,
            19.0,
            self.player_state.open_popover == Some(PlayerPopover::Settings),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            cx.stop_propagation();
            this.player_state.open_popover =
                if this.player_state.open_popover == Some(PlayerPopover::Settings) {
                    None
                } else {
                    Some(PlayerPopover::Settings)
                };
            cx.notify();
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
        .on_click(cx.listener(|_, _, window, cx| {
            cx.stop_propagation();
            window.toggle_fullscreen();
        }))
        .into_any_element();

        let bottom_bar = render_player_bottom_bar(
            timeline,
            play_btn,
            back10_btn,
            fwd10_btn,
            next_ep_btn,
            volume_control,
            position,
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
