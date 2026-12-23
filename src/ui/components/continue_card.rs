//! Canonical `16:9` Continue Watching still card (`ContinueWatchingCard`).
//!
//! Displays landscape artwork, bottom scrim, `3px` progress bar, right-aligned tabular
//! remaining time, and an explicit Play button (honoring `stream_selection_mode`).

#![forbid(unsafe_code)]

use gpui::{
    AnyElement, Div, FontWeight, MouseButton, SharedString, Stateful, div, prelude::*, px, rgba,
};
use suyori_contracts::suyori::api::v1::CanonicalMedia;

use super::action_pill::artwork_image;
use crate::ui::format::{backdrop_url, format_minutes, pick_title};
use crate::ui::icons::{IconName, icon};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{RADIUS_FULL, RADIUS_MD, THEME, scrim_card_bottom, tabular_nums};

/// Render a `16:9` Continue Watching card (`312px` desktop / `344px` ultrawide).
///
/// The explicit play button (`play_button`) resumes playback directly, while clicking
/// the outer card opens Title Details.
pub(crate) fn continue_watching_card(
    id: impl Into<SharedString>,
    media: &CanonicalMedia,
    width_px: f32,
    cache: &ImageCache,
    play_button: AnyElement,
) -> Stateful<Div> {
    let height_px = (width_px * 9.0 / 16.0).round();
    let title = pick_title(&media.metadata.titles);
    let domain = media.r#ref.domain.as_known();
    let url = backdrop_url(media);
    let entry = media.profile_entry.as_option();
    let progress_ep = entry.map(|e| e.progress_count).unwrap_or(0);
    let total_eps = media.metadata.total_episodes.unwrap_or(0);
    let next_ep = progress_ep.saturating_add(1);
    let ratio = (total_eps > 0 && progress_ep > 0)
        .then(|| (progress_ep as f32 / total_eps as f32).clamp(0.05, 0.98));

    let ep_subtitle = if total_eps > 0 {
        format!("Ep {next_ep} of {total_eps}")
    } else if progress_ep > 0 {
        format!("Episode {next_ep}")
    } else {
        "Episode 1".to_owned()
    };
    let runtime_text = media
        .metadata
        .runtime_seconds
        .filter(|&s| s > 0)
        .map(format_minutes);

    let mut still = div()
        .w(px(width_px))
        .h(px(height_px))
        .rounded(RADIUS_MD)
        .overflow_hidden()
        .relative()
        .bg(THEME.artwork_fallback)
        .child(artwork_image(cache, url.as_deref(), domain))
        .child(div().absolute().inset_0().bg(scrim_card_bottom()))
        .child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(play_button),
        );
    if let Some(r) = ratio {
        still = still.child(
            div()
                .absolute()
                .bottom(px(0.0))
                .left(px(0.0))
                .right(px(0.0))
                .h(px(3.0))
                .bg(THEME.player_progress_track)
                .child(
                    div()
                        .h_full()
                        .w(px((width_px * r).round()))
                        .bg(THEME.player_card_progress_fill),
                ),
        );
    }

    div()
        .id(id.into())
        .w(px(width_px))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .cursor_pointer()
        .child(still)
        .child(
            div()
                .pt(px(8.0))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(THEME.text_primary)
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .when_some(runtime_text, |d, rt| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .text_color(THEME.text_secondary)
                            .text_size(px(12.0))
                            .font_features(tabular_nums())
                            .child(rt),
                    )
                }),
        )
        .child(
            div()
                .pt(px(2.0))
                .text_color(THEME.text_tertiary)
                .text_size(px(12.0))
                .font_features(tabular_nums())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(ep_subtitle),
        )
}

/// Circular translucent Play affordance overlaid on Continue Watching stills.
pub(crate) fn continue_play_circle(id: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id.into())
        .w(px(42.0))
        .h(px(42.0))
        .rounded(RADIUS_FULL)
        .bg(rgba(0x0909_0BC8))
        .border_1()
        .border_color(THEME.border_strong)
        .hover(|s| s.bg(rgba(0x2727_2AF2)).border_color(THEME.brand_accent))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon(IconName::Play, 18.0, THEME.text_primary))
}
