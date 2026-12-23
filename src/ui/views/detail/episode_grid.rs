//! Visual `16:9` Episode Grid & Season selector for Title Details.
//!
//! Dimmed watched episodes with checkmarks, highlighted next unwatched episode,
//! subtle `Filler`/`Recap` badges, per-episode `Versions` button (`ListPlaybackOptions`),
//! and `...` watched/unwatched overflow actions.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;

use gpui::{AnyElement, Div, FontWeight, MouseButton, div, prelude::*, px, rgba};
use suyori_contracts::suyori::api::v1::{CanonicalMedia, GetMediaResponse};
use suyori_contracts::suyori::plugin::v1::EpisodeMetadata;
use time::OffsetDateTime;

use crate::ui::components::action_pill::{artwork_image, badge_pill, icon_button};
use crate::ui::format::{
    episode_still_url, format_minutes, format_short_date, pick_synopsis, pick_title,
};
use crate::ui::icons::{IconName, icon};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{RADIUS_FULL, RADIUS_LG, RADIUS_MD, RADIUS_XS, THEME, tabular_nums};

/// Extract distinct sorted season numbers for multi-season Shows.
pub(crate) fn available_seasons(episodes: &[EpisodeMetadata]) -> Vec<u32> {
    let set: BTreeSet<u32> = episodes
        .iter()
        .filter_map(|ep| ep.episode_ref.season_number)
        .collect();
    set.into_iter().collect()
}

/// Render the Episodes section header, optional season selector, and 2/3-column episode grid.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_episode_section(
    total_count: usize,
    season_tabs: Vec<AnyElement>,
    sort_btn: AnyElement,
    unwatched_btn: Option<AnyElement>,
    episode_cards: Vec<AnyElement>,
) -> Div {
    let mut header_right = div().flex().items_center().gap(px(8.0)).child(sort_btn);
    if let Some(btn) = unwatched_btn {
        header_right = header_right.child(btn);
    }

    let mut sec = div().w_full().flex().flex_col().gap(px(14.0));

    if !season_tabs.is_empty() {
        sec = sec.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .children(season_tabs),
        );
    }

    sec = sec.child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(THEME.text_primary)
                            .child("Episodes"),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_features(tabular_nums())
                            .text_color(THEME.text_tertiary)
                            .child(total_count.to_string()),
                    ),
            )
            .child(header_right),
    );

    if episode_cards.is_empty() {
        sec.child(
            div()
                .py(px(36.0))
                .text_size(px(14.0))
                .text_color(THEME.text_tertiary)
                .child("No episodes match this filter."),
        )
    } else {
        sec.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(16.0))
                .children(episode_cards),
        )
    }
}

/// Visual state computed for an individual episode card.
pub(crate) struct EpisodeVisualState {
    pub watched: bool,
    pub is_next_up: bool,
    pub is_unaired: bool,
    pub progress_ratio: Option<f32>,
}

/// Derive watched / next-up / unaired visual hierarchy from profile library entry & timestamp.
pub(crate) fn episode_visual_state(
    details: &GetMediaResponse,
    ep: &EpisodeMetadata,
    next_ep_id: Option<&str>,
) -> EpisodeVisualState {
    let ep_id = ep.episode_ref.canonical_episode_id.as_str();
    let entry = details.media.profile_entry.as_option();
    let watched = entry.is_some_and(|e| {
        e.watched_episode_ids.iter().any(|id| id == ep_id)
            || (e.progress_count > 0
                && ep
                    .episode_ref
                    .episode_number
                    .is_some_and(|n| n <= e.progress_count))
    });
    let is_next_up = next_ep_id.is_some_and(|id| id == ep_id) && !watched;
    let now_ts = OffsetDateTime::now_utc().unix_timestamp();
    let is_unaired = ep
        .aired_at
        .as_option()
        .is_some_and(|ts| ts.seconds > now_ts);
    EpisodeVisualState {
        watched,
        is_next_up,
        is_unaired,
        progress_ratio: None,
    }
}

/// Render a canonical `16:9` `EpisodeCard` (zero outer card border except subtle next-up highlight).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_episode_card(
    idx: usize,
    media: &CanonicalMedia,
    ep: &EpisodeMetadata,
    visual: &EpisodeVisualState,
    card_width_px: f32,
    cache: &ImageCache,
    versions_btn: AnyElement,
    more_btn: AnyElement,
    overflow_menu: Option<AnyElement>,
) -> gpui::Stateful<Div> {
    let ep_title = pick_title(&ep.titles);
    let headline = match (
        ep.episode_ref.episode_number,
        ep_title == "Untitled" || ep_title.is_empty(),
    ) {
        (Some(ep_num), true) => format!("Episode {ep_num}"),
        (Some(ep_num), false) => format!("{ep_num}. {ep_title}"),
        (None, true) => "Special".to_owned(),
        (None, false) => ep_title,
    };
    let synopsis = pick_synopsis(&ep.synopses).unwrap_or_default();
    let still = episode_still_url(ep, media);
    let domain = media.r#ref.domain.as_known();

    let duration_label = ep.runtime_seconds.filter(|&s| s > 0).map(format_minutes);

    let meta_line = ep
        .aired_at
        .as_option()
        .and_then(format_short_date)
        .map(|date| {
            if visual.is_unaired {
                format!("Airs {date}")
            } else {
                date
            }
        })
        .unwrap_or_default();

    let mut still_box = div()
        .w(px(192.0))
        .h(px(108.0))
        .rounded(RADIUS_MD)
        .overflow_hidden()
        .relative()
        .flex_shrink_0()
        .bg(THEME.artwork_fallback)
        .child(artwork_image(cache, still.as_deref(), domain));

    if visual.watched {
        still_box = still_box.opacity(0.6);
        still_box = still_box.child(
            div()
                .absolute()
                .top(px(6.0))
                .right(px(6.0))
                .w(px(22.0))
                .h(px(22.0))
                .rounded(RADIUS_FULL)
                .bg(rgba(0x0909_0BD8))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(IconName::Check, 13.0, THEME.status_watching)),
        );
    }

    if let Some(dur) = duration_label {
        still_box = still_box.child(
            div()
                .absolute()
                .bottom(px(6.0))
                .left(px(6.0))
                .px(px(6.0))
                .py(px(2.0))
                .rounded(RADIUS_XS)
                .bg(rgba(0x0909_0BCC))
                .text_size(px(11.0))
                .font_features(tabular_nums())
                .text_color(THEME.text_primary)
                .child(dur),
        );
    }

    if let Some(ratio) = visual.progress_ratio {
        still_box = still_box.child(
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
                        .w(px((192.0 * ratio).round()))
                        .bg(THEME.player_card_progress_fill),
                ),
        );
    }

    let mut meta_row = div().flex().flex_wrap().items_center().gap(px(6.0)).child(
        div()
            .text_size(px(12.0))
            .font_features(tabular_nums())
            .text_color(THEME.text_tertiary)
            .child(meta_line),
    );
    if ep.is_filler == Some(true) {
        meta_row = meta_row.child(badge_pill("Filler", THEME.badge_filler, None));
    }
    if ep.is_recap == Some(true) {
        meta_row = meta_row.child(badge_pill("Recap", THEME.badge_neutral, None));
    }

    let mut card = div()
        .id(format!("episode-card-{idx}"))
        .w(px(card_width_px))
        .p(px(10.0))
        .rounded(RADIUS_LG)
        .relative()
        .bg(if visual.is_next_up {
            THEME.surface_elevated
        } else {
            rgba(0x0000_0000)
        })
        .hover(|s| s.bg(THEME.surface_elevated))
        .cursor_pointer()
        .flex()
        .items_start()
        .gap(px(14.0));

    if visual.is_next_up {
        card = card.border_1().border_color(THEME.border_default);
    }
    if visual.is_unaired {
        card = card.opacity(0.55);
    }

    card = card
        .child(still_box)
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_features(tabular_nums())
                        .text_color(if visual.watched {
                            THEME.text_secondary
                        } else {
                            THEME.text_primary
                        })
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(headline),
                )
                .child(meta_row)
                .when(!synopsis.is_empty(), |d| {
                    d.child(
                        div()
                            .max_h(px(38.0))
                            .overflow_hidden()
                            .text_size(px(13.0))
                            .line_height(px(18.0))
                            .text_color(THEME.text_secondary)
                            .child(synopsis),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .flex_shrink_0()
                .child(versions_btn)
                .child(more_btn),
        );

    if let Some(menu) = overflow_menu {
        card = card.child(menu);
    }
    card
}

/// Subtle per-episode `Versions` icon button (`32×32px`).
pub(crate) fn episode_versions_btn(idx: usize) -> gpui::Stateful<Div> {
    icon_button(format!("ep-ver-{idx}"), IconName::Layers, 32.0, false)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// Subtle per-episode `...` overflow menu button (`32×32px`).
pub(crate) fn episode_more_btn(idx: usize) -> gpui::Stateful<Div> {
    icon_button(
        format!("ep-more-{idx}"),
        IconName::MoreVertical,
        32.0,
        false,
    )
    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
