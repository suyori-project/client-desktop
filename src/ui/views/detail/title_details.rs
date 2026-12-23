//! Separated Title Details view (Option C).
//!
//! Full-bleed backdrop hero + anchored `2:3` poster + compact metadata + ONE dominant
//! primary `Play`/`Resume` CTA + `Versions` + inline status/score/notes popovers +
//! conditional per-title conflict banner + episodes section + Related Seasons rail.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, deferred, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::GetMediaResponse;
use suyori_contracts::suyori::common::v1::{MediaDomain, WatchStatus};

pub(crate) use super::detail_controls::{
    detail_popover_card, relation_card, score_pill_button, status_dropdown_pill,
};

use crate::ui::components::action_pill::{artwork_image, badge_pill, skeleton_box};
use crate::ui::format::{
    backdrop_url, format_media_kind, format_short_date, pick_subtitle, pick_synopsis, pick_title,
    poster_url, release_status_label,
};
use crate::ui::image_cache::ImageCache;
use crate::ui::stability::DeferredLoad;
use crate::ui::theme::{
    RADIUS_FULL, RADIUS_LG, RADIUS_MD, THEME, scrim_hero_bottom, scrim_hero_left, shadow_modal,
    tabular_nums,
};

/// Active inline popover state on Title Details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DetailPopover {
    Status,
    Score,
    EditNotes,
}

/// Interactive state for the Title Details screen.
#[derive(Default)]
pub(crate) struct TitleDetailState {
    pub active_media_id: Option<String>,
    pub data: Option<GetMediaResponse>,
    pub load: DeferredLoad,
    pub error: Option<String>,
    pub synopsis_expanded: bool,
    pub selected_season: Option<u32>,
    pub reverse_episodes: bool,
    pub unwatched_only: bool,
    pub open_popover: Option<DetailPopover>,
    pub open_episode_menu: Option<String>,
    pub draft_score: u32,
    pub draft_progress: u32,
    pub draft_rewatch: u32,
}

/// Adaptive primary CTA label (`Resume Ep 4`, `Resume S02E04`, `Play Episode 1`, `Play`, `Rewatch`).
pub(crate) fn detail_primary_cta_label(details: &GetMediaResponse) -> String {
    let media = &details.media;
    let is_movie = media.r#ref.domain.as_known() == Some(MediaDomain::Movie);
    if let Some(entry) = media.profile_entry.as_option() {
        if entry.status.as_known() == Some(WatchStatus::Completed) {
            return "Rewatch".to_owned();
        }
        if is_movie {
            return if entry.progress_count > 0 {
                "Resume".to_owned()
            } else {
                "Play".to_owned()
            };
        }
        if let Some(next_ep) = next_unwatched_episode(details) {
            let code = crate::ui::format::episode_code(next_ep);
            return if entry.progress_count > 0 || !entry.watched_episode_ids.is_empty() {
                format!("Resume {code}")
            } else {
                format!("Play {code}")
            };
        }
    }
    if is_movie || details.episodes.is_empty() {
        "Play".to_owned()
    } else {
        "Play Episode 1".to_owned()
    }
}

/// Return the next unwatched episode (or first episode if none watched yet).
pub(crate) fn next_unwatched_episode(
    details: &GetMediaResponse,
) -> Option<&suyori_contracts::suyori::plugin::v1::EpisodeMetadata> {
    let entry = details.media.profile_entry.as_option();
    let watched_ids: &[String] = entry
        .map(|e| e.watched_episode_ids.as_slice())
        .unwrap_or(&[]);
    let progress_count = entry.map_or(0, |e| e.progress_count);
    details
        .episodes
        .iter()
        .find(|ep| {
            let id = &ep.episode_ref.canonical_episode_id;
            !watched_ids.iter().any(|w| w == id)
                && ep
                    .episode_ref
                    .episode_number
                    .is_some_and(|n| n > progress_count)
        })
        .or_else(|| details.episodes.first())
}

/// Exact-geometry loading skeleton for Title Details (hero, poster, actions, episode cards).
pub(crate) fn render_detail_skeleton(is_ultrawide: bool) -> Div {
    let hero_h = if is_ultrawide { 500.0 } else { 440.0 };
    let pad_x = if is_ultrawide { 48.0 } else { 32.0 };
    let poster_w: f32 = if is_ultrawide { 210.0 } else { 190.0 };
    let poster_h = (poster_w * 1.5_f32).round();
    let card_w = if is_ultrawide { 740.0 } else { 640.0 };

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            div()
                .w_full()
                .min_h(px(hero_h))
                .bg(THEME.canvas_subtle)
                .pt(px(88.0))
                .pb(px(28.0))
                .px(px(pad_x))
                .flex()
                .items_end()
                .gap(px(28.0))
                .child(skeleton_box(poster_w, poster_h))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(12.0))
                        .child(skeleton_box(360.0, 40.0))
                        .child(skeleton_box(280.0, 18.0))
                        .child(skeleton_box(540.0, 62.0))
                        .child(
                            div()
                                .pt(px(8.0))
                                .flex()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .w(px(164.0))
                                        .h(px(44.0))
                                        .rounded(RADIUS_FULL)
                                        .bg(THEME.surface_elevated),
                                )
                                .child(
                                    div()
                                        .w(px(124.0))
                                        .h(px(44.0))
                                        .rounded(RADIUS_FULL)
                                        .bg(THEME.surface_elevated),
                                )
                                .child(
                                    div()
                                        .w(px(88.0))
                                        .h(px(44.0))
                                        .rounded(RADIUS_FULL)
                                        .bg(THEME.surface_elevated),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .px(px(pad_x))
                .pt(px(24.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(skeleton_box(140.0, 24.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .gap(px(16.0))
                        .children((0..4).map(|_| {
                            div()
                                .w(px(card_w))
                                .h(px(128.0))
                                .p(px(10.0))
                                .rounded(RADIUS_LG)
                                .bg(THEME.surface_elevated)
                                .flex()
                                .items_start()
                                .gap(px(14.0))
                                .child(skeleton_box(192.0, 108.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.0))
                                        .child(skeleton_box(220.0, 18.0))
                                        .child(skeleton_box(120.0, 14.0))
                                        .child(skeleton_box(320.0, 34.0)),
                                )
                        })),
                ),
        )
}

/// Render the Title Details hero, anchored `2:3` poster, metadata, inline controls,
/// non-displacing conflict badge overlay, episode grid section, and Related Seasons rail.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_title_details(
    details: &GetMediaResponse,
    state: &TitleDetailState,
    cache: &ImageCache,
    is_ultrawide: bool,
    back_btn: AnyElement,
    primary_cta: AnyElement,
    status_pill: AnyElement,
    score_pill: AnyElement,
    edit_btn: AnyElement,
    synopsis_toggle: Option<AnyElement>,
    active_popover: Option<AnyElement>,
    conflict_banner: Option<AnyElement>,
    episodes_section: Option<AnyElement>,
    relation_cards: Vec<AnyElement>,
) -> Div {
    let media = &details.media;
    let domain = media.r#ref.domain.as_known();
    let hero_h = if is_ultrawide { 500.0 } else { 440.0 };
    let pad_x = if is_ultrawide { 48.0 } else { 32.0 };
    let poster_w: f32 = if is_ultrawide { 210.0 } else { 190.0 };
    let poster_h = (poster_w * 1.5_f32).round();

    let title = pick_title(&media.metadata.titles);
    let subtitle = pick_subtitle(&media.metadata.titles, &title);
    let synopsis = pick_synopsis(&media.metadata.synopses).unwrap_or_default();
    let backdrop = backdrop_url(media);
    let poster = poster_url(media);

    let mut meta_parts = Vec::new();
    if let Some(year) = media.metadata.release_year {
        meta_parts.push(year.to_string());
    }
    meta_parts.push(format_media_kind(media).to_owned());
    if let Some(total) = media.metadata.total_episodes.filter(|&e| e > 0) {
        meta_parts.push(format!("{total} Episodes"));
    }
    if let Some(st) = media
        .metadata
        .release_status
        .as_known()
        .and_then(release_status_label)
    {
        meta_parts.push(st.to_owned());
    }
    if let Some(score) = media.metadata.community_score.filter(|&s| s > 0.0) {
        if score > 10.0 {
            meta_parts.push(format!("{score:.0}%"));
        } else {
            meta_parts.push(format!("{score:.1}"));
        }
    }
    if let Some(studio) = media.metadata.studios.first() {
        meta_parts.push(studio.clone());
    }
    let meta_line = meta_parts.join(" · ");

    let next_airing_line = media
        .metadata
        .next_airing_at
        .as_option()
        .and_then(format_short_date)
        .map(|date| match media.metadata.next_airing_episode {
            Some(ep) => format!("Episode {ep} airs {date}"),
            None => format!("Next episode airs {date}"),
        });

    let hero_band =
        div()
            .w_full()
            .min_h(px(hero_h))
            .relative()
            .bg(THEME.canvas_subtle)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .overflow_hidden()
                    .child(div().absolute().inset_0().child(artwork_image(
                        cache,
                        backdrop.as_deref(),
                        domain,
                    )))
                    .child(div().absolute().inset_0().bg(scrim_hero_left()))
                    .child(div().absolute().inset_0().bg(scrim_hero_bottom())),
            )
            .child(
                div()
                    .absolute()
                    .top(px(20.0))
                    .left(px(pad_x))
                    .child(back_btn),
            )
            // Non-displacing reserved overlay slot so late-arriving conflicts never shift controls.
            .when_some(conflict_banner, |d, banner| {
                d.child(
                    div()
                        .id("detail-conflict-slot")
                        .absolute()
                        .top(px(20.0))
                        .right(px(pad_x))
                        .child(banner),
                )
            })
            .child(
                div()
                    .relative()
                    .pt(px(88.0))
                    .pb(px(28.0))
                    .px(px(pad_x))
                    .max_w(px(1440.0))
                    .flex()
                    .items_end()
                    .gap(px(28.0))
                    .child(
                        div()
                            .w(px(poster_w))
                            .h(px(poster_h))
                            .rounded(RADIUS_MD)
                            .overflow_hidden()
                            .flex_shrink_0()
                            .shadow(shadow_modal())
                            .bg(THEME.artwork_fallback)
                            .child(artwork_image(cache, poster.as_deref(), domain)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(36.0))
                                    .line_height(px(42.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(THEME.text_primary)
                                    .child(title),
                            )
                            .when_some(subtitle, |d, sub| {
                                d.child(
                                    div()
                                        .text_size(px(14.0))
                                        .text_color(THEME.text_secondary)
                                        .child(sub),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_features(tabular_nums())
                                    .text_color(THEME.text_secondary)
                                    .child(meta_line),
                            )
                            .when(!media.metadata.genres.is_empty(), |d| {
                                d.child(
                                    div().pt(px(2.0)).flex().flex_wrap().gap(px(6.0)).children(
                                        media.metadata.genres.iter().take(5).map(|g| {
                                            badge_pill(g.clone(), THEME.badge_neutral, None)
                                        }),
                                    ),
                                )
                            })
                            .when_some(next_airing_line, |d, airing| {
                                d.child(
                                    div()
                                        .pt(px(2.0))
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .font_features(tabular_nums())
                                        .text_color(THEME.brand_accent)
                                        .child(airing),
                                )
                            })
                            .when(!synopsis.is_empty(), |d| {
                                let mut syn_box = div()
                                    .max_w(px(660.0))
                                    .text_size(px(14.0))
                                    .line_height(px(21.0))
                                    .text_color(THEME.text_secondary)
                                    .child(synopsis);
                                if !state.synopsis_expanded {
                                    syn_box = syn_box.max_h(px(64.0)).overflow_hidden();
                                }
                                let mut wrap = div().flex().flex_col().gap(px(4.0)).child(syn_box);
                                if let Some(toggle) = synopsis_toggle {
                                    wrap = wrap.child(toggle);
                                }
                                d.child(wrap)
                            })
                            .child(
                                div()
                                    .id("detail-hero-actions")
                                    .relative()
                                    .pt(px(12.0))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(primary_cta)
                                    .child(status_pill)
                                    .child(score_pill)
                                    .child(edit_btn)
                                    .when_some(active_popover, |d, pop| {
                                        d.child(
                                            deferred(
                                                div()
                                                    .id("detail-active-popover-anchor")
                                                    .absolute()
                                                    .top_full()
                                                    .left_0()
                                                    .pt(px(8.0))
                                                    .child(pop),
                                            )
                                            .with_priority(20),
                                        )
                                    }),
                            ),
                    ),
            );

    let mut root = div().w_full().flex().flex_col().child(hero_band);

    if let Some(ep_sec) = episodes_section {
        root = root.child(div().px(px(pad_x)).pt(px(24.0)).child(ep_sec));
    }

    if !relation_cards.is_empty() {
        root = root.child(
            div()
                .w_full()
                .px(px(pad_x))
                .pt(px(32.0))
                .pb(px(40.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child("Related"),
                )
                .child(
                    div()
                        .id("detail-relations-scroll")
                        .w_full()
                        .overflow_x_scroll()
                        .pb(px(8.0))
                        .flex()
                        .items_start()
                        .gap(px(14.0))
                        .children(relation_cards),
                ),
        );
    }

    root
}
