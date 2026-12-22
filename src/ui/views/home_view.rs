//! Home & Domain shelves view (Hero Spotlight + `16:9` Continue Watching + `2:3` Poster Shelves).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::RenderedShelf;

use crate::ui::components::action_pill::{badge_pill, skeleton_box};
use crate::ui::theme::{THEME, tabular_nums};

/// Determine whether a server shelf represents Continue Watching (`16:9` stills).
pub(crate) fn is_continue_watching_shelf(shelf: &RenderedShelf) -> bool {
    let id = shelf.shelf_id.to_ascii_lowercase();
    let title = shelf.title.to_ascii_lowercase();
    id.contains("continue") || title.contains("continue watching")
}

/// Render a horizontal shelf section with title, optional quiet degraded badge, and card strip.
pub(crate) fn render_shelf_section(
    shelf: &RenderedShelf,
    pad_x: f32,
    cards: Vec<AnyElement>,
) -> Div {
    let mut header = div()
        .px(px(pad_x))
        .pb(px(12.0))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child(shelf.title.clone()),
                )
                .when(shelf.degraded, |d| {
                    d.child(badge_pill(
                        "Some sources unavailable",
                        THEME.badge_filler,
                        None,
                    ))
                }),
        );
    header = header.child(
        div()
            .text_size(px(12.0))
            .font_features(tabular_nums())
            .text_color(THEME.text_tertiary)
            .child(format!("{} titles", shelf.items.len())),
    );

    div()
        .w_full()
        .pt(px(24.0))
        .flex()
        .flex_col()
        .child(header)
        .child(
            div()
                .id(format!("shelf-scroll-{}", shelf.shelf_id))
                .w_full()
                .overflow_x_scroll()
                .px(px(pad_x))
                .pb(px(8.0))
                .flex()
                .items_start()
                .gap(px(16.0))
                .children(cards),
        )
}

/// Render matching loading skeletons for Home (hero + 4 stills + 7 posters) with zero layout shift.
pub(crate) fn render_home_skeleton(is_ultrawide: bool) -> Div {
    let pad_x = if is_ultrawide { 48.0 } else { 32.0 };
    let hero_h = if is_ultrawide { 600.0 } else { 540.0 };
    let still_w = if is_ultrawide { 344.0 } else { 312.0 };
    let poster_w = if is_ultrawide { 200.0 } else { 184.0 };

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(div().w_full().h(px(hero_h)).bg(THEME.surface_elevated))
        .child(
            div()
                .px(px(pad_x))
                .pt(px(24.0))
                .flex()
                .gap(px(16.0))
                .children((0..4).map(|_| skeleton_box(still_w, (still_w * 9.0 / 16.0).round()))),
        )
        .child(
            div()
                .px(px(pad_x))
                .pt(px(28.0))
                .flex()
                .gap(px(16.0))
                .children((0..7).map(|_| skeleton_box(poster_w, (poster_w * 1.5).round()))),
        )
}

/// Render the concise first-use welcome state when shelves are empty.
pub(crate) fn render_empty_home(search_btn: AnyElement, tracker_btn: AnyElement) -> Div {
    div()
        .w_full()
        .py(px(120.0))
        .px(px(32.0))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.0))
        .child(
            div()
                .text_size(px(20.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(THEME.text_primary)
                .child("Nothing here yet"),
        )
        .child(
            div()
                .text_size(px(14.0))
                .text_color(THEME.text_secondary)
                .child("Search for a title or connect a tracker to fill your shelves."),
        )
        .child(
            div()
                .pt(px(8.0))
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(search_btn)
                .child(tracker_btn),
        )
}
