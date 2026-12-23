//! Full-bleed edge-to-edge Hero Spotlight carousel with dual scrims.
//!
//! Anchors metadata bottom-left with ONE dominant white `Play`/`Resume` pill and
//! a subtle `Details` secondary pill.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, Stateful, div, prelude::*, px, rgba};
use suyori_contracts::suyori::api::v1::CanonicalMedia;

use crate::ui::components::action_pill::artwork_image;
use crate::ui::format::{backdrop_url, pick_synopsis, pick_title};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{RADIUS_FULL, THEME, scrim_hero_bottom, scrim_hero_left, tabular_nums};

/// Render the full-bleed Hero Spotlight (`540px` desktop / `600px` ultrawide)
/// with smooth fixed-height crossfade transitions (zero layout jitter).
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_hero_spotlight(
    media: &CanonicalMedia,
    prev_backdrop_url: Option<&str>,
    crossfade_alpha: f32,
    cache: &ImageCache,
    is_ultrawide: bool,
    play_cta: AnyElement,
    details_cta: AnyElement,
    dot_elements: Vec<AnyElement>,
    prev_arrow: Option<AnyElement>,
    next_arrow: Option<AnyElement>,
) -> Stateful<Div> {
    let height = if is_ultrawide { 600.0 } else { 540.0 };
    let pad_x = if is_ultrawide { 48.0 } else { 32.0 };
    let pad_b = if is_ultrawide { 40.0 } else { 32.0 };
    let max_meta_w = if is_ultrawide { 640.0 } else { 560.0 };

    let title = pick_title(&media.metadata.titles);
    let synopsis = pick_synopsis(&media.metadata.synopses)
        .map(|s| truncate_synopsis(&s, 220))
        .unwrap_or_default();
    let url = backdrop_url(media);
    let domain = media.r#ref.domain.as_known();

    let mut meta_parts = Vec::new();
    if let Some(year) = media.metadata.release_year {
        meta_parts.push(year.to_string());
    }
    if let Some(score) = media.metadata.community_score.filter(|&s| s > 0.0) {
        if score > 10.0 {
            meta_parts.push(format!("{score:.0}%"));
        } else {
            meta_parts.push(format!("{score:.1}"));
        }
    }
    if let Some(eps) = media.metadata.total_episodes.filter(|&e| e > 0) {
        meta_parts.push(format!("{eps} Episodes"));
    }
    let genres: Vec<&str> = media
        .metadata
        .genres
        .iter()
        .take(3)
        .map(String::as_str)
        .collect();
    if !genres.is_empty() {
        meta_parts.push(genres.join(", "));
    }
    let meta_line = meta_parts.join(" · ");

    let alpha = crossfade_alpha.clamp(0.0, 1.0);
    let mut hero = div()
        .id("home-hero-spotlight")
        .w_full()
        .h(px(height))
        .relative()
        .overflow_hidden()
        .bg(THEME.canvas_subtle)
        .when(alpha < 0.999 && prev_backdrop_url.is_some(), |d| {
            d.child(div().absolute().inset_0().child(artwork_image(
                cache,
                prev_backdrop_url,
                domain,
            )))
        })
        .child(
            div()
                .absolute()
                .inset_0()
                .opacity(alpha)
                .child(artwork_image(cache, url.as_deref(), domain)),
        )
        .child(div().absolute().inset_0().bg(scrim_hero_left()))
        .child(div().absolute().inset_0().bg(scrim_hero_bottom()))
        .child(
            div()
                .absolute()
                .bottom(px(pad_b))
                .left(px(pad_x))
                .max_w(px(max_meta_w))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(36.0))
                        .line_height(px(42.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(THEME.text_primary)
                        .child(title),
                )
                .when(!meta_line.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(14.0))
                            .font_features(tabular_nums())
                            .text_color(THEME.text_secondary)
                            .child(meta_line),
                    )
                })
                .when(!synopsis.is_empty(), |d| {
                    d.child(
                        div()
                            .max_h(px(64.0))
                            .overflow_hidden()
                            .text_size(px(14.0))
                            .line_height(px(21.0))
                            .text_color(THEME.text_secondary)
                            .child(synopsis),
                    )
                })
                .child(
                    div()
                        .pt(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(play_cta)
                        .child(details_cta),
                ),
        );

    if !dot_elements.is_empty() {
        hero = hero.child(
            div()
                .absolute()
                .right(px(pad_x))
                .bottom(px(pad_b))
                .flex()
                .items_center()
                .gap(px(6.0))
                .children(dot_elements),
        );
    }

    if let Some(prev) = prev_arrow {
        hero = hero.child(
            div()
                .absolute()
                .left(px(16.0))
                .top(px(height * 0.45))
                .child(prev),
        );
    }
    if let Some(next) = next_arrow {
        hero = hero.child(
            div()
                .absolute()
                .right(px(16.0))
                .top(px(height * 0.45))
                .child(next),
        );
    }

    hero
}

/// Build a single pagination dot (`20px` active pill `#F4F4F6`, `6px` inactive `#FFFFFF47`).
pub(crate) fn hero_dot(idx: usize, active: bool) -> gpui::Stateful<Div> {
    div()
        .id(format!("hero-dot-{idx}"))
        .h(px(6.0))
        .w(px(if active { 20.0 } else { 6.0 }))
        .rounded(RADIUS_FULL)
        .bg(if active {
            THEME.action_primary_bg
        } else {
            rgba(0xFFFF_FF47)
        })
        .cursor_pointer()
}

/// Compute adaptive CTA label (`Resume Ep 4` / `Play`) for the hero spotlight.
pub(crate) fn hero_play_label(media: &CanonicalMedia) -> String {
    if let Some(entry) = media.profile_entry.as_option()
        && entry.progress_count > 0
    {
        let next = entry.progress_count.saturating_add(1);
        if media
            .metadata
            .total_episodes
            .is_none_or(|total| total == 0 || next <= total)
        {
            return format!("Resume Ep {next}");
        }
    }
    "Play".to_owned()
}

/// Truncate synopsis cleanly at a word boundary with an explicit ellipsis when exceeding `max_chars`.
pub(crate) fn truncate_synopsis(text: &str, max_chars: usize) -> String {
    let cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.chars().count() <= max_chars {
        return cleaned;
    }
    let slice: String = cleaned.chars().take(max_chars).collect();
    let cut = slice
        .rfind(' ')
        .filter(|&i| i > max_chars / 2)
        .unwrap_or(slice.len());
    format!("{}…", slice[..cut].trim_end_matches([' ', ',', ';', ':']))
}

#[cfg(test)]
mod tests {
    use super::truncate_synopsis;

    #[test]
    fn truncate_synopsis_adds_clean_word_boundary_ellipsis() {
        assert_eq!(truncate_synopsis("Short synopsis.", 40), "Short synopsis.");
        let long = "An elven mage and her companions embark on a quiet journey across northern kingdoms after defeating the demon king.";
        let out = truncate_synopsis(long, 50);
        assert!(out.ends_with('…'));
        assert!(out.chars().count() <= 51);
        assert!(!out.contains("kin…"));
    }
}
