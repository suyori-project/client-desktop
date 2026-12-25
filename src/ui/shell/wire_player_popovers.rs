//! `RootView` render wiring for Cinema Player popovers (Settings, Audio/Subtitles, Watch Together).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::root_view::RootView;
use crate::app::PlaybackProgress;
use crate::ui::components::action_pill::{filter_chip, primary_pill, secondary_pill};
use crate::ui::components::text_input::text_field_box;
use crate::ui::player::popovers::{
    PlayerPopover, TracksTab, format_track_label, popover_toggle_row, render_settings_popover,
    render_tracks_popover, render_watch_together_popover, track_option_row,
};
use crate::ui::theme::{THEME, tabular_nums};
use crate::ui::views::settings_modal::segment_pill;
use crate::ui::worker::WorkerRequest;
use crate::video::MpvTrackKind;

/// Format subtitle delay cleanly (`0.0s` at zero, `+0.5s` when positive, `-0.5s` when negative).
pub(crate) fn format_subtitle_delay(seconds: f64) -> String {
    if !seconds.is_finite() || seconds.abs() < 0.05 {
        "0.0s".to_owned()
    } else if seconds > 0.0 {
        format!("+{seconds:.1}s")
    } else {
        format!("{seconds:.1}s")
    }
}

impl RootView {
    pub(super) fn render_active_player_popover(
        &mut self,
        pop: PlayerPopover,
        mpv: &crate::video::MpvState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match pop {
            PlayerPopover::Settings => {
                let speeds = [0.5_f64, 0.75, 1.0, 1.25, 1.5, 2.0];
                let speed_btns: Vec<AnyElement> = speeds
                    .into_iter()
                    .map(|rate| {
                        let active = (mpv.speed - rate).abs() < 0.05;
                        filter_chip(format!("spd-{rate}"), format!("{rate}×"), active)
                            .flex_1()
                            .justify_center()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let _ = this.video_player.borrow().set_speed(rate);
                                cx.notify();
                            }))
                            .into_any_element()
                    })
                    .collect();

                let auto_next = popover_toggle_row(
                    "ps-autonext",
                    "Auto next episode",
                    self.player_state.auto_next,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.auto_next = !this.player_state.auto_next;
                    cx.notify();
                }))
                .into_any_element();

                let auto_skip_intro = popover_toggle_row(
                    "ps-autoskip",
                    "Auto-skip intro",
                    self.player_state.auto_skip_intro,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.auto_skip_intro = !this.player_state.auto_skip_intro;
                    cx.notify();
                }))
                .into_any_element();

                let auto_skip_outro = popover_toggle_row(
                    "ps-autoskip-outro",
                    "Auto-skip outro",
                    self.player_state.auto_skip_outro,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.auto_skip_outro = !this.player_state.auto_skip_outro;
                    cx.notify();
                }))
                .into_any_element();

                let cur_delay = mpv.sub_delay;
                let sub_delay = div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(THEME.text_primary)
                            .child("Subtitle delay"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(filter_chip("ps-delay-dec", "-0.5s", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ = this
                                        .video_player
                                        .borrow()
                                        .set_subtitle_delay(cur_delay - 0.5);
                                    cx.notify();
                                }),
                            ))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .font_features(tabular_nums())
                                    .text_color(THEME.text_primary)
                                    .child(format_subtitle_delay(cur_delay)),
                            )
                            .child(filter_chip("ps-delay-inc", "+0.5s", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ = this
                                        .video_player
                                        .borrow()
                                        .set_subtitle_delay(cur_delay + 0.5);
                                    cx.notify();
                                }),
                            )),
                    )
                    .into_any_element();

                let preserve_ass = !mpv.ass_override;
                let ass_row = popover_toggle_row("ps-ass", "Original ASS styling", preserve_ass)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let _ = this
                            .video_player
                            .borrow()
                            .set_preserve_ass_styling(!preserve_ass);
                        cx.notify();
                    }))
                    .into_any_element();

                let deband_row = popover_toggle_row("ps-deband", "Deband shader", mpv.deband)
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        let _ = this.video_player.borrow().toggle_deband();
                        cx.notify();
                    }))
                    .into_any_element();

                let stats_row =
                    popover_toggle_row("ps-stats", "Stats for Nerds", self.player_state.stats_open)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.player_state.stats_open = !this.player_state.stats_open;
                            cx.notify();
                        }))
                        .into_any_element();

                render_settings_popover(
                    speed_btns,
                    auto_next,
                    auto_skip_intro,
                    auto_skip_outro,
                    sub_delay,
                    ass_row,
                    deband_row,
                    stats_row,
                )
                .into_any_element()
            }
            PlayerPopover::Tracks => {
                let sub_btn = segment_pill(
                    "trk-tab-sub",
                    "Subtitles",
                    self.player_state.tracks_tab == TracksTab::Subtitles,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.tracks_tab = TracksTab::Subtitles;
                    cx.notify();
                }))
                .into_any_element();
                let aud_btn = segment_pill(
                    "trk-tab-aud",
                    "Audio",
                    self.player_state.tracks_tab == TracksTab::Audio,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.player_state.tracks_tab = TracksTab::Audio;
                    cx.notify();
                }))
                .into_any_element();

                let mut rows: Vec<AnyElement> = Vec::new();
                if self.player_state.tracks_tab == TracksTab::Subtitles {
                    let sub_tracks: Vec<_> = mpv
                        .tracks
                        .iter()
                        .filter(|t| t.kind == MpvTrackKind::Subtitle)
                        .collect();
                    let has_selected_sub = sub_tracks.iter().any(|t| t.selected);
                    rows.push(
                        track_option_row(
                            "sub-off".to_owned(),
                            "Off".to_owned(),
                            String::new(),
                            !mpv.subtitles || !has_selected_sub,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            let _ = this.video_player.borrow().select_subtitle_track(None);
                            cx.notify();
                        }))
                        .into_any_element(),
                    );
                    if sub_tracks.is_empty() {
                        rows.push(
                            div()
                                .px(px(10.0))
                                .py(px(12.0))
                                .text_size(px(13.0))
                                .text_color(THEME.text_tertiary)
                                .child("No subtitle tracks available")
                                .into_any_element(),
                        );
                    } else {
                        for t in sub_tracks {
                            let tid = t.id;
                            let (label, meta) = format_track_label(t);
                            rows.push(
                                track_option_row(
                                    format!("sub-{tid}"),
                                    label,
                                    meta,
                                    mpv.subtitles && t.selected,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ =
                                        this.video_player.borrow().select_subtitle_track(Some(tid));
                                    cx.notify();
                                }))
                                .into_any_element(),
                            );
                        }
                    }
                } else {
                    for t in mpv.tracks.iter().filter(|t| t.kind == MpvTrackKind::Audio) {
                        let tid = t.id;
                        let (label, meta) = format_track_label(t);
                        rows.push(
                            track_option_row(format!("aud-{tid}"), label, meta, t.selected)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ =
                                        this.video_player.borrow().select_audio_track(Some(tid));
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                    }
                    if rows.is_empty() {
                        rows.push(
                            div()
                                .px(px(10.0))
                                .py(px(12.0))
                                .text_size(px(13.0))
                                .text_color(THEME.text_tertiary)
                                .child("No audio tracks available")
                                .into_any_element(),
                        );
                    }
                }

                render_tracks_popover(self.player_state.tracks_tab, sub_btn, aud_btn, rows)
                    .into_any_element()
            }
            PlayerPopover::WatchTogether => {
                let sample = mpv.progress().unwrap_or(PlaybackProgress {
                    position_seconds: mpv.position.unwrap_or(0.0),
                    duration_seconds: mpv.duration.unwrap_or(0.0),
                    paused: mpv.paused,
                });
                let room_input = text_field_box("wt-room-input", &self.room_code_field, None)
                    .h(px(36.0))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.blur_all_fields();
                        this.room_code_field.focused = true;
                        cx.notify();
                    }))
                    .into_any_element();

                let create_btn = primary_pill("wt-create", "Create room", None)
                    .h(px(36.0))
                    .w_full()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(sess) = &this.player_state.session {
                            this.send(WorkerRequest::CreateRoom {
                                media_id: sess.canonical_media_id.clone(),
                                episode_id: sess.canonical_episode_id.clone(),
                                sample,
                            });
                        }
                        cx.notify();
                    }))
                    .into_any_element();

                let join_btn = secondary_pill("wt-join", "Join room", None)
                    .h(px(36.0))
                    .w_full()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let code = this.room_code_field.value.trim().to_owned();
                        if !code.is_empty() {
                            this.room_code_field.focused = false;
                            this.send(WorkerRequest::JoinRoom {
                                room_id: code,
                                sample,
                            });
                            cx.notify();
                        }
                    }))
                    .into_any_element();

                let mpv_speed = mpv.speed.clamp(0.25, 4.0);
                let resync_btn = secondary_pill("wt-resync", "Resync", None)
                    .h(px(34.0))
                    .flex_1()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.send(WorkerRequest::SyncRoom {
                            playing: !sample.paused,
                            position_seconds: sample.position_seconds,
                            playback_rate: mpv_speed,
                            sample,
                        });
                        this.show_toast("Room synced", false);
                        cx.notify();
                    }))
                    .into_any_element();

                let leave_btn = secondary_pill("wt-leave", "Leave", None)
                    .h(px(34.0))
                    .flex_1()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.send(WorkerRequest::LeaveRoom);
                        cx.notify();
                    }))
                    .into_any_element();

                render_watch_together_popover(
                    self.player_state.active_room.as_ref(),
                    room_input,
                    create_btn,
                    join_btn,
                    resync_btn,
                    leave_btn,
                )
                .into_any_element()
            }
        }
    }
}
