//! Secondary **Stats for Nerds** diagnostics overlay — HIDDEN BY DEFAULT.
//!
//! Monospace telemetry (`FallbackTrace`, renderer transport, GPU adapter, codecs)
//! is strictly confined to this secondary overflow panel.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, MouseButton, Stateful, div, prelude::*, px};
use suyori_contracts::suyori::common::v1::FallbackTrace;

use crate::ui::components::action_pill::icon_button;
use crate::ui::format::delivery_mode_label;
use crate::ui::icons::IconName;
use crate::ui::theme::{FONT_MONO, RADIUS_LG, RADIUS_SM, THEME, shadow_popover, tabular_nums};
use crate::video::MpvState;

/// Secondary **Stats for Nerds** diagnostics overlay — HIDDEN BY DEFAULT.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_stats_for_nerds(
    mpv: &MpvState,
    transport: &str,
    adapter: &str,
    session_id: &str,
    trace: Option<&FallbackTrace>,
    close_btn: AnyElement,
) -> Stateful<Div> {
    let delivery = trace
        .and_then(|t| t.selected_mode.as_known())
        .map(delivery_mode_label)
        .unwrap_or("Direct");
    let video_summary = if mpv.video_width > 0 && mpv.video_height > 0 {
        format!(
            "{} · {}×{} ({})",
            mpv.video_codec.to_uppercase(),
            mpv.video_width,
            mpv.video_height,
            if mpv.hw_pixel_format.is_empty() {
                &mpv.pixel_format
            } else {
                &mpv.hw_pixel_format
            }
        )
    } else {
        mpv.video_codec.to_uppercase()
    };
    let audio_summary = if mpv.audio_codec.is_empty() {
        "—".to_owned()
    } else if mpv.audio_channels > 0 {
        format!(
            "{} ({} ch)",
            mpv.audio_codec.to_uppercase(),
            mpv.audio_channels
        )
    } else {
        mpv.audio_codec.to_uppercase()
    };

    let stat_row = |k: &'static str, v: String| {
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(THEME.text_tertiary)
                    .child(k),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_right()
                    .text_color(THEME.text_primary)
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(v),
            )
    };

    let mut card = div()
        .id("player-stats-for-nerds")
        .absolute()
        .top(px(80.0))
        .left(px(24.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .w(px(368.0))
        .max_h(px(460.0))
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_frosted)
        .border_1()
        .border_color(THEME.border_subtle)
        .shadow(shadow_popover())
        .font_family(FONT_MONO)
        .font_features(tabular_nums())
        .text_size(px(11.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .pb(px(4.0))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child("Stats for Nerds"),
                )
                .child(close_btn),
        )
        .child(stat_row("Renderer", format!("libmpv ({transport})")))
        .child(stat_row("GPU", adapter.to_owned()))
        .child(stat_row(
            "HW Decode",
            if mpv.hwdec_current.is_empty() {
                "software".to_owned()
            } else {
                mpv.hwdec_current.clone()
            },
        ))
        .child(stat_row("Delivery", delivery.to_owned()))
        .child(stat_row("Video", video_summary))
        .child(stat_row("Audio", audio_summary))
        .child(stat_row("Buffer", format!("{:.1}s", mpv.cache_duration)))
        .child(stat_row("Dropped", mpv.dropped_frames.to_string()))
        .child(stat_row("Session", session_id.to_owned()));

    if let Some(ft) = trace {
        card = card
            .child(
                div()
                    .w_full()
                    .h(px(1.0))
                    .my(px(4.0))
                    .bg(THEME.border_subtle),
            )
            .child(
                div()
                    .text_color(THEME.brand_accent)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("FallbackTrace"),
            )
            .child(stat_row("Trace ID", ft.trace_id.clone()))
            .child(stat_row("Source", ft.selected_source_plugin_id.clone()));
        if !ft.transform_worker_plugin_id.is_empty() {
            card = card.child(stat_row("Transform", ft.transform_worker_plugin_id.clone()));
        }
        if !ft.decisions.is_empty() {
            let mut list = div()
                .id("stats-trace-decisions")
                .max_h(px(120.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(4.0));
            for d in ft.decisions.iter().take(12) {
                list = list.child(
                    div()
                        .p(px(6.0))
                        .rounded(RADIUS_SM)
                        .bg(THEME.surface_overlay)
                        .text_color(THEME.text_secondary)
                        .child(format!("{} · {} — {}", d.step, d.outcome, d.reason)),
                );
            }
            card = card.child(list);
        }
    }

    card
}

/// Compact close button for Stats for Nerds overlay.
pub(crate) fn stats_close_btn() -> Stateful<Div> {
    icon_button("stats-close-btn", IconName::X, 24.0, false)
}
