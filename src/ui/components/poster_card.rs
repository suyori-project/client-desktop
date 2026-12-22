//! Canonical borderless `2:3` poster card primitive (`PosterCard`).
//!
//! Zero outer card borders. Clicking ALWAYS opens Title Details — never auto-plays.

#![forbid(unsafe_code)]

use gpui::{Div, FontWeight, SharedString, Stateful, div, prelude::*, px, rgba};
use suyori_contracts::suyori::api::v1::CanonicalMedia;

use super::action_pill::artwork_image;
use crate::ui::format::{
    format_media_kind, pick_title, poster_url, watch_status_color, watch_status_label,
};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{RADIUS_MD, RADIUS_XS, THEME, shadow_card_hover, tabular_nums};

/// Render a borderless `2:3` poster card at `width_px` (`184px` desktop / `200px` ultrawide).
pub(crate) fn poster_card(
    id: impl Into<SharedString>,
    media: &CanonicalMedia,
    width_px: f32,
    cache: &ImageCache,
) -> Stateful<Div> {
    let height_px = (width_px * 1.5).round();
    let title = pick_title(&media.metadata.titles);
    let domain = media.r#ref.domain.as_known();
    let url = poster_url(media);
    let entry = media.profile_entry.as_option();
    let status = entry.and_then(|e| e.status.as_known());

    let progress_ratio = entry
        .zip(media.metadata.total_episodes)
        .filter(|(e, total)| e.progress_count > 0 && *total > 0)
        .map(|(e, total)| (e.progress_count as f32 / total as f32).clamp(0.0, 1.0));

    let score_text = entry
        .and_then(|e| e.score_normalized)
        .map(|s| format!("{s}%"))
        .or_else(|| {
            media
                .metadata
                .community_score
                .filter(|&s| s > 0.0)
                .map(|s| {
                    if s > 10.0 {
                        format!("{s:.0}%")
                    } else {
                        format!("{s:.1}")
                    }
                })
        });

    let mut caption_parts = Vec::new();
    if let Some(year) = media.metadata.release_year {
        caption_parts.push(year.to_string());
    }
    caption_parts.push(format_media_kind(media).to_owned());
    if let Some(e) = entry {
        if let Some(total) = media.metadata.total_episodes.filter(|&t| t > 0) {
            caption_parts.push(format!("{} / {}", e.progress_count, total));
        } else if let Some(st) = status {
            caption_parts.push(watch_status_label(st).to_owned());
        }
    }
    let caption = caption_parts.join(" · ");

    let mut art_box = div()
        .w(px(width_px))
        .h(px(height_px))
        .rounded(RADIUS_MD)
        .overflow_hidden()
        .relative()
        .bg(THEME.artwork_fallback)
        .child(artwork_image(cache, url.as_deref(), domain));

    if let Some(score) = score_text {
        art_box = art_box.child(
            div()
                .absolute()
                .top(px(8.0))
                .right(px(8.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(RADIUS_XS)
                .bg(rgba(0x0909_0BCC))
                .text_color(THEME.text_primary)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(tabular_nums())
                .child(score),
        );
    }

    if let Some(ratio) = progress_ratio {
        art_box = art_box.child(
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
                        .w(px((width_px * ratio).round()))
                        .bg(THEME.player_card_progress_fill),
                ),
        );
    }

    let mut title_row = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .pt(px(8.0));
    if let Some(st) = status {
        title_row = title_row.child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .rounded(px(99.0))
                .bg(watch_status_color(st))
                .flex_shrink_0(),
        );
    }
    title_row = title_row.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .text_ellipsis()
            .whitespace_nowrap()
            .text_color(THEME.text_primary)
            .text_size(px(14.0))
            .font_weight(FontWeight::MEDIUM)
            .child(title),
    );

    div()
        .id(id.into())
        .w(px(width_px))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .cursor_pointer()
        .hover(|s| s.shadow(shadow_card_hover()))
        .child(art_box)
        .child(title_row)
        .child(
            div()
                .pt(px(2.0))
                .text_color(THEME.text_tertiary)
                .text_size(px(12.0))
                .font_features(tabular_nums())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(caption),
        )
}
