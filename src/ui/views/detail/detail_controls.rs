//! Inline library controls (Status dropdown pill, Score pill, popover container)
//! and Related Seasons card for the Title Details view.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::CanonicalMediaRelation;
use suyori_contracts::suyori::common::v1::WatchStatus;

use crate::ui::components::action_pill::artwork_image;
use crate::ui::format::{pick_title, relation_label, watch_status_color, watch_status_label};
use crate::ui::icons::{IconName, icon};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{RADIUS_FULL, RADIUS_LG, RADIUS_SM, THEME, shadow_popover, tabular_nums};

/// Build the inline Status dropdown pill (`Watching` / `On Hold` / `+ Add to Library`).
pub(crate) fn status_dropdown_pill(status: Option<WatchStatus>) -> gpui::Stateful<Div> {
    let mut btn = div()
        .id("detail-status-pill")
        .h(px(44.0))
        .px(px(18.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.surface_interactive)
        .hover(|s| s.bg(THEME.surface_interactive_hover))
        .text_color(THEME.text_primary)
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer();
    match status {
        Some(st) => {
            btn = btn
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .rounded(RADIUS_FULL)
                        .bg(watch_status_color(st)),
                )
                .child(watch_status_label(st));
        }
        None => {
            btn = btn
                .child(icon(IconName::Plus, 16.0, THEME.text_primary))
                .child("Add to Library");
        }
    }
    btn
}

/// Build the inline Score pill (`Star` + `88%` or `Rate`).
pub(crate) fn score_pill_button(score: Option<u32>) -> gpui::Stateful<Div> {
    let label = score.map_or_else(|| "Rate".to_owned(), |s| format!("{s}%"));
    div()
        .id("detail-score-pill")
        .h(px(44.0))
        .px(px(16.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.surface_interactive)
        .hover(|s| s.bg(THEME.surface_interactive_hover))
        .text_color(THEME.text_primary)
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .font_features(tabular_nums())
        .flex()
        .items_center()
        .gap(px(6.0))
        .cursor_pointer()
        .child(icon(
            IconName::Star,
            16.0,
            if score.is_some() {
                THEME.status_on_hold
            } else {
                THEME.text_secondary
            },
        ))
        .child(label)
}

/// Build one horizontal `RelationCard` (`280px`) linking to a sequel/prequel/side story.
pub(crate) fn relation_card(
    idx: usize,
    rel: &CanonicalMediaRelation,
    poster_url: Option<&str>,
    cache: &ImageCache,
) -> gpui::Stateful<Div> {
    let kind = rel
        .relation_type
        .as_known()
        .map(relation_label)
        .unwrap_or("RELATED");
    let title = pick_title(&rel.titles);
    let domain = rel.target.domain.as_known();

    div()
        .id(format!("detail-rel-{idx}"))
        .w(px(280.0))
        .flex_shrink_0()
        .p(px(10.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_elevated)
        .hover(|s| s.bg(THEME.surface_interactive))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .w(px(56.0))
                .h(px(84.0))
                .rounded(RADIUS_SM)
                .overflow_hidden()
                .flex_shrink_0()
                .child(artwork_image(cache, poster_url, domain)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.brand_accent)
                        .child(kind),
                )
                .child(
                    div()
                        .max_h(px(40.0))
                        .overflow_hidden()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child(title),
                ),
        )
}

/// Floating glass popover container anchored beneath the inline library bar.
pub(crate) fn detail_popover_card(content: AnyElement) -> Div {
    div()
        .w(px(380.0))
        .max_w(px(420.0))
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_overlay)
        .border_1()
        .border_color(THEME.border_default)
        .shadow(shadow_popover())
        .occlude()
        .child(content)
}
