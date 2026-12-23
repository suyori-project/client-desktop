//! Search & Discovery view with natural search bar, domain pills, active filter chips,
//! and responsive 6-column (Desktop) / 10-column (Ultrawide) borderless `2:3` poster grid.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::CanonicalMedia;
use suyori_contracts::suyori::common::v1::MediaDomain;

use crate::ui::components::action_pill::{filter_chip, skeleton_box};
use crate::ui::components::text_input::TextFieldState;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{THEME, tabular_nums};

/// Local sort order for Discovery & Search results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum DiscoverSort {
    #[default]
    Relevance,
    YearDesc,
    ScoreDesc,
    TitleAsc,
}

impl DiscoverSort {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Relevance => "Relevance",
            Self::YearDesc => "Newest",
            Self::ScoreDesc => "Top rated",
            Self::TitleAsc => "Title A–Z",
        }
    }

    pub(crate) const fn next(self) -> Self {
        match self {
            Self::Relevance => Self::YearDesc,
            Self::YearDesc => Self::ScoreDesc,
            Self::ScoreDesc => Self::TitleAsc,
            Self::TitleAsc => Self::Relevance,
        }
    }
}

/// Active client-side filter state for the Discovery & Search screen.
#[derive(Debug, Clone, Default)]
pub(crate) struct DiscoverFilters {
    pub domain: Option<MediaDomain>,
    pub genre: Option<String>,
    pub year: Option<u32>,
    pub sort: DiscoverSort,
}

impl DiscoverFilters {
    pub(crate) fn active_count(&self) -> usize {
        usize::from(self.domain.is_some())
            + usize::from(self.genre.is_some())
            + usize::from(self.year.is_some())
            + usize::from(self.sort != DiscoverSort::Relevance)
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Filter and sort candidate items cleanly on the client.
    pub(crate) fn apply<'a>(&self, items: &'a [CanonicalMedia]) -> Vec<&'a CanonicalMedia> {
        let mut out: Vec<&CanonicalMedia> = items
            .iter()
            .filter(|m| {
                if let Some(dom) = self.domain
                    && m.r#ref.domain.as_known() != Some(dom)
                {
                    return false;
                }
                if let Some(g) = &self.genre
                    && !m
                        .metadata
                        .genres
                        .iter()
                        .any(|mg| mg.eq_ignore_ascii_case(g))
                {
                    return false;
                }
                if let Some(y) = self.year
                    && m.metadata.release_year != Some(y)
                {
                    return false;
                }
                true
            })
            .collect();

        match self.sort {
            DiscoverSort::Relevance => {}
            DiscoverSort::YearDesc => {
                out.sort_by_key(|a| std::cmp::Reverse(a.metadata.release_year));
            }
            DiscoverSort::ScoreDesc => {
                out.sort_by(|a, b| {
                    b.metadata
                        .community_score
                        .partial_cmp(&a.metadata.community_score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            DiscoverSort::TitleAsc => {
                out.sort_by(|a, b| {
                    let ta = crate::ui::format::pick_title(&a.metadata.titles);
                    let tb = crate::ui::format::pick_title(&b.metadata.titles);
                    ta.to_lowercase().cmp(&tb.to_lowercase())
                });
            }
        }
        out
    }
}

/// Render the Search & Discovery view header, filter strip, and responsive poster grid.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_discover_view(
    search_input: AnyElement,
    domain_chips: Vec<AnyElement>,
    genre_chips: Vec<AnyElement>,
    sort_chip: AnyElement,
    clear_all_chip: Option<AnyElement>,
    result_count: usize,
    loading: bool,
    query: &str,
    error_banner: Option<AnyElement>,
    cards: Vec<AnyElement>,
    is_ultrawide: bool,
) -> Div {
    let pad_x = if is_ultrawide { 48.0 } else { 32.0 };
    let poster_w: f32 = if is_ultrawide { 200.0 } else { 184.0 };
    let poster_h = (poster_w * 1.5).round();

    let mut filter_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .children(domain_chips)
        .child(div().w(px(1.0)).h(px(18.0)).bg(THEME.border_subtle))
        .children(genre_chips)
        .child(sort_chip);
    if let Some(clear) = clear_all_chip {
        filter_row = filter_row.child(clear);
    }

    let content: AnyElement = if loading {
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_x(px(16.0))
            .gap_y(px(22.0))
            .children((0..12).map(|_| {
                div()
                    .w(px(poster_w))
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(skeleton_box(poster_w, poster_h))
                    .child(skeleton_box(poster_w * 0.78, 16.0))
                    .child(skeleton_box(poster_w * 0.52, 13.0))
            }))
            .into_any_element()
    } else if cards.is_empty() {
        let msg = if query.trim().is_empty() {
            "Type a title above or pick a genre to explore.".to_owned()
        } else {
            format!("No titles match \"{}\".", query.trim())
        };
        div()
            .w_full()
            .py(px(80.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.0))
            .child(icon(IconName::Search, 28.0, THEME.text_tertiary))
            .child(
                div()
                    .text_size(px(15.0))
                    .text_color(THEME.text_secondary)
                    .child(msg),
            )
            .into_any_element()
    } else {
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .gap_x(px(16.0))
            .gap_y(px(22.0))
            .children(cards)
            .into_any_element()
    };

    let mut root = div()
        .w_full()
        .px(px(pad_x))
        .py(px(24.0))
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child("Search & Discover"),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_features(tabular_nums())
                        .text_color(THEME.text_tertiary)
                        .child(format!("{result_count} titles")),
                ),
        )
        .child(div().max_w(px(640.0)).w_full().child(search_input))
        .child(filter_row);

    if let Some(err) = error_banner {
        root = root.child(err);
    }

    root.child(div().pt(px(8.0)).child(content))
}

/// Helper building a dismissible active filter pill or selectable domain chip.
pub(crate) fn discover_domain_chip(label: &str, active: bool) -> gpui::Stateful<Div> {
    filter_chip(format!("disc-dom-{label}"), label.to_owned(), active)
}

/// Helper building the clickable search bar box.
pub(crate) fn discover_search_box(field: &TextFieldState) -> gpui::Stateful<Div> {
    crate::ui::components::text_input::text_field_box(
        "discover-search-input",
        field,
        Some(IconName::Search),
    )
}
