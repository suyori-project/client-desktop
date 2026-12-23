//! `RootView` render wiring for the translucent `760px` Stream Version Selector modal.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{AnyElement, Context, div, prelude::*, px};

use super::root_view::{RootView, Route};
use crate::ui::components::action_pill::{filter_chip, secondary_pill};
use crate::ui::icons::IconName;
use crate::ui::player::stream_selector::{
    is_cached_or_direct, modal_backdrop_overlay, modal_header_icon, render_stream_row,
    render_stream_selector_modal, resume_label, resume_toggle_bar, stream_filter_chip,
};
use crate::ui::stability::{MODAL_FADE_DURATION, prefers_reduced_motion, transition_opacity};
use crate::ui::theme::THEME;
use crate::ui::views::settings_modal::segment_pill;
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(super) fn render_stream_selector_overlay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let state = self.selector.clone();
        let now = Instant::now();
        let show_skeleton = state
            .load
            .should_show_skeleton(!state.options.is_empty(), now);
        let (modal_opacity, _) = transition_opacity(
            state.opened_at,
            MODAL_FADE_DURATION,
            now,
            prefers_reduced_motion(),
        );

        let refresh_btn = modal_header_icon("ss-refresh", IconName::RefreshCw)
            .on_click(cx.listener(|this, _, _, cx| {
                // Keep existing rows visible during background refresh; never flash skeletons.
                let seq = this.selector.load.begin(Instant::now());
                this.selector.error = None;
                if this.selector.options.is_empty() {
                    this.schedule_skeleton_reveal(cx);
                }
                this.send(WorkerRequest::ListPlaybackOptions {
                    media_id: this.selector.canonical_media_id.clone(),
                    episode_id: this.selector.canonical_episode_id.clone(),
                    bypass_cache: true,
                    seq,
                });
                cx.notify();
            }))
            .into_any_element();

        let close_btn = modal_header_icon("ss-close", IconName::X)
            .on_click(cx.listener(|this, _, _, cx| {
                this.selector.open = false;
                if this.route == Route::Player {
                    this.player_state.wake_hud();
                    this.schedule_hud_autohide_check(cx);
                }
                cx.notify();
            }))
            .into_any_element();

        let resume_toggle = state.resume_seconds.filter(|&s| s > 10.0).map(|secs| {
            let res_btn = segment_pill(
                "ss-resume",
                &resume_label(secs),
                !state.start_from_beginning,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.selector.start_from_beginning = false;
                cx.notify();
            }))
            .into_any_element();
            let start_btn = segment_pill("ss-start", "From the start", state.start_from_beginning)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.selector.start_from_beginning = true;
                    cx.notify();
                }))
                .into_any_element();
            resume_toggle_bar(secs, state.start_from_beginning, res_btn, start_btn)
                .into_any_element()
        });

        let mut filter_chips: Vec<AnyElement> = state
            .available_filters()
            .into_iter()
            .map(|f| {
                let active = state.active_filters.contains(&f);
                stream_filter_chip(f, active)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if active {
                            this.selector.active_filters.remove(&f);
                        } else {
                            this.selector.active_filters.insert(f);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        let filtered = state.filtered_options();
        if !state.active_filters.is_empty() && filtered.is_empty() {
            filter_chips.push(
                filter_chip("ss-reset-filters", "Reset filters", false)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selector.active_filters.clear();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }

        let empty_or_error = if let Some(err) = &state.error {
            Some(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(THEME.text_secondary)
                            .child(err.clone()),
                    )
                    .child(
                        secondary_pill("ss-retry", "Retry", None).on_click(cx.listener(
                            |this, _, _, cx| {
                                let seq = this.selector.load.begin(Instant::now());
                                this.selector.error = None;
                                if this.selector.options.is_empty() {
                                    this.schedule_skeleton_reveal(cx);
                                }
                                this.send(WorkerRequest::ListPlaybackOptions {
                                    media_id: this.selector.canonical_media_id.clone(),
                                    episode_id: this.selector.canonical_episode_id.clone(),
                                    bypass_cache: true,
                                    seq,
                                });
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element(),
            )
        } else if !state.load.is_in_flight() && filtered.is_empty() {
            let msg = if state.permitted_options().is_empty() {
                "No playable streams found for this title."
            } else {
                "No versions match your active filters."
            };
            Some(
                div()
                    .text_size(px(14.0))
                    .text_color(THEME.text_secondary)
                    .child(msg)
                    .into_any_element(),
            )
        } else {
            None
        };

        let rows: Vec<AnyElement> = filtered
            .iter()
            .enumerate()
            .map(|(i, opt)| {
                let opt_id = opt.option_id.clone();
                let cached = is_cached_or_direct(opt);
                let is_playing = state.active_option_id.as_deref() == Some(opt_id.as_str());
                let is_acq = state.acquiring_option_id.as_deref() == Some(opt_id.as_str());
                let prog = is_acq.then_some(state.cache_progress.as_ref()).flatten();
                let cancel_btn = is_acq.then(|| {
                    filter_chip(format!("ss-cancel-acq-{i}"), "Cancel", false)
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.selector.acquiring_option_id = None;
                            this.selector.cache_progress = None;
                            this.send(WorkerRequest::StopPlayback(None));
                            cx.notify();
                        }))
                        .into_any_element()
                });
                render_stream_row(i, opt, is_playing, prog, cancel_btn)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let start_seconds = this.selector.effective_start_seconds();
                        if !cached {
                            this.selector.acquiring_option_id = Some(opt_id.clone());
                        }
                        this.send(WorkerRequest::ResolvePlayback {
                            media_id: this.selector.canonical_media_id.clone(),
                            episode_id: this.selector.canonical_episode_id.clone(),
                            preferred_option_id: Some(opt_id.clone()),
                            acquire_uncached: !cached,
                            start_seconds,
                        });
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        let modal = render_stream_selector_modal(
            &state,
            show_skeleton,
            modal_opacity,
            refresh_btn,
            close_btn,
            resume_toggle,
            filter_chips,
            rows,
            empty_or_error,
        );
        modal_backdrop_overlay("stream-selector-backdrop", modal.into_any_element())
            .on_click(cx.listener(|this, _, _, cx| {
                this.selector.open = false;
                if this.route == Route::Player {
                    this.player_state.wake_hud();
                    this.schedule_hud_autohide_check(cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }
}
