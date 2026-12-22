//! 4-tier high-density scannable `StreamRow` and modal chrome helpers
//! for the Stream Version Selector.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, div, prelude::*, px, rgba};
use suyori_contracts::suyori::api::v1::RankedStreamOption;
use suyori_contracts::suyori::common::v1::CacheProgress;
use suyori_contracts::suyori::plugin::v1::AvailabilityState;

use super::stream_selector::{StreamQuickFilter, is_cached_or_direct};
use crate::ui::components::action_pill::{badge_pill, filter_chip, icon_button};
use crate::ui::format::{
    format_stream_metrics, format_stream_specs, format_timestamp, hdr_badge_label,
};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{FONT_MONO, RADIUS_FULL, RADIUS_LG, THEME, tabular_nums};

/// Build the 4-tier high-density scannable `StreamRow` (zero raw Unicode emoji).
pub(crate) fn render_stream_row(
    idx: usize,
    opt: &RankedStreamOption,
    is_playing: bool,
    acquiring_progress: Option<&CacheProgress>,
    cancel_btn: Option<AnyElement>,
) -> gpui::Stateful<Div> {
    let cached = is_cached_or_direct(opt);
    let specs = format_stream_specs(opt);
    let metrics = format_stream_metrics(opt);

    let mut badges: Vec<AnyElement> = Vec::new();
    if let Some(h) = opt.height.filter(|&h| h > 0) {
        let palette = if h >= 2160 {
            THEME.badge_4k
        } else if h >= 1080 {
            THEME.badge_1080p
        } else {
            THEME.badge_neutral
        };
        badges.push(badge_pill(format!("{h}p"), palette, None).into_any_element());
    }
    if cached {
        let label = if opt.availability.as_known() == Some(AvailabilityState::OnDemandStreamable) {
            "Direct"
        } else {
            "Cached"
        };
        badges.push(badge_pill(label, THEME.badge_cached, Some(IconName::Zap)).into_any_element());
    } else if opt.acquisition_allowed {
        badges.push(
            badge_pill(
                "Cache & Play",
                THEME.badge_neutral,
                Some(IconName::CloudDownload),
            )
            .into_any_element(),
        );
    }
    if let Some(tier) = opt.source_tier.as_deref()
        && tier.eq_ignore_ascii_case("remux")
    {
        badges.push(badge_pill("REMUX", THEME.badge_remux, None).into_any_element());
    }
    if let Some(hdr) = hdr_badge_label(
        opt.hdr_profile.and_then(|h| h.as_known()),
        opt.dolby_vision_profile.and_then(|d| d.as_known()),
    ) {
        let palette = if hdr.starts_with("DV") {
            THEME.badge_dv
        } else {
            THEME.badge_hdr
        };
        badges.push(badge_pill(hdr, palette, None).into_any_element());
    }
    if opt.dual_audio == Some(true) {
        badges.push(badge_pill("Dual Audio", THEME.badge_dual_audio, None).into_any_element());
    }
    if opt.badges.iter().any(|b| b.eq_ignore_ascii_case("ass")) {
        badges.push(badge_pill("ASS", THEME.badge_ass, None).into_any_element());
    }
    if let Some(group) = opt.release_group.as_deref().filter(|g| !g.is_empty()) {
        badges.push(badge_pill(group.to_owned(), THEME.badge_neutral, None).into_any_element());
    }
    if let Some(rev) = opt.revision_tag.as_deref().filter(|r| !r.is_empty()) {
        badges.push(badge_pill(rev.to_owned(), THEME.badge_neutral, None).into_any_element());
    }

    let play_ic = if cached {
        IconName::Play
    } else {
        IconName::CloudDownload
    };

    let mut stack = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .children(badges),
                )
                .when(is_playing, |d| {
                    d.child(badge_pill("Playing", THEME.badge_dual_audio, None))
                }),
        );

    if !specs.is_empty() {
        stack = stack.child(
            div()
                .text_size(px(13.0))
                .text_color(THEME.text_secondary)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(specs),
        );
    }

    if !metrics.is_empty() {
        stack = stack.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.0))
                .font_features(tabular_nums())
                .text_color(THEME.text_secondary)
                .child(icon(IconName::HardDrive, 13.0, THEME.text_tertiary))
                .child(metrics),
        );
    }

    if !opt.release_title.is_empty() {
        stack = stack.child(
            div()
                .font_family(FONT_MONO)
                .text_size(px(11.0))
                .text_color(THEME.text_tertiary)
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(opt.release_title.clone()),
        );
    }

    if let Some(progress) = acquiring_progress {
        let pct = progress.progress_percent.unwrap_or(0).min(100);
        let mut prog_row = div()
            .pt(px(6.0))
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_features(tabular_nums())
                            .text_color(THEME.brand_accent)
                            .child(format!("Preparing stream… {pct}%")),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.0))
                            .rounded(RADIUS_FULL)
                            .bg(THEME.player_progress_track)
                            .child(
                                div()
                                    .h_full()
                                    .w(px(f32::from(pct as u16) * 4.5))
                                    .rounded(RADIUS_FULL)
                                    .bg(THEME.brand_accent),
                            ),
                    ),
            );
        if let Some(cancel) = cancel_btn {
            prog_row = prog_row.child(cancel);
        }
        stack = stack.child(prog_row);
    }

    div()
        .id(format!("stream-row-{idx}"))
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_overlay)
        .border_1()
        .border_color(if is_playing {
            THEME.brand_accent
        } else {
            THEME.border_subtle
        })
        .hover(|s| s.bg(THEME.surface_interactive))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .w(px(36.0))
                .h(px(36.0))
                .rounded(RADIUS_FULL)
                .bg(THEME.surface_interactive)
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(play_ic, 16.0, THEME.text_primary)),
        )
        .child(stack)
}

/// Build the `Resume from MM:SS | From the start` segmented toggle container.
pub(crate) fn resume_toggle_bar(
    resume_seconds: f64,
    start_from_beginning: bool,
    resume_btn: AnyElement,
    start_btn: AnyElement,
) -> Div {
    let _ = (resume_seconds, start_from_beginning);
    div()
        .w_full()
        .p(px(4.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.surface_overlay)
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(resume_btn)
        .child(start_btn)
}

/// Helper label for the Resume toggle pill.
pub(crate) fn resume_label(seconds: f64) -> String {
    format!("Resume from {}", format_timestamp(seconds))
}

/// Helper building quick filter chip for `StreamQuickFilter`.
pub(crate) fn stream_filter_chip(filter: StreamQuickFilter, active: bool) -> gpui::Stateful<Div> {
    filter_chip(format!("sf-{}", filter.label()), filter.label(), active)
}

/// Helper building modal header refresh/close icon buttons.
pub(crate) fn modal_header_icon(id: &'static str, ic: IconName) -> gpui::Stateful<Div> {
    icon_button(id, ic, 36.0, false)
}

/// Translucent full-viewport backdrop behind modals (`elevation.scrims.modalBackdrop`).
pub(crate) fn modal_backdrop_overlay(id: &'static str, child: AnyElement) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .bg(rgba(0x0909_0BBD))
        .flex()
        .items_center()
        .justify_center()
        .child(child)
}
