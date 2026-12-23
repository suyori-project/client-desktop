//! `RootView` render wiring for Home/Domain Shelves and Search/Discovery.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::time::Instant;

use gpui::{AnyElement, Context, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::{CanonicalMedia, StreamSelectionMode};
use suyori_contracts::suyori::common::v1::MediaDomain;

use super::nav_rail::NavDestination;
use super::root_view::RootView;
use crate::ui::components::action_pill::{
    error_banner, filter_chip, icon_button, primary_pill, primary_split_chevron,
    primary_split_main, primary_split_pill, secondary_pill,
};
use crate::ui::components::continue_card::{continue_play_circle, continue_watching_card};
use crate::ui::components::poster_card::poster_card;
use crate::ui::format::backdrop_url;
use crate::ui::icons::IconName;
use crate::ui::stability::{HERO_CROSSFADE_DURATION, prefers_reduced_motion, transition_opacity};
use crate::ui::theme::THEME;
use crate::ui::views::discover_view::{
    discover_domain_chip, discover_search_box, render_discover_view,
};
use crate::ui::views::hero::{hero_dot, hero_play_label, render_hero_spotlight};
use crate::ui::views::home_view::{
    is_continue_watching_shelf, render_empty_home, render_home_skeleton, render_shelf_section,
};
use crate::ui::views::settings_modal::SettingsTab;
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(super) fn render_home_screen(
        &mut self,
        dest: NavDestination,
        is_ultrawide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let placement = dest.placement().unwrap_or("home");
        let now = Instant::now();
        let has_shelves = self.shelves_by_placement.contains_key(placement);
        if self.shelves_load.should_show_skeleton(has_shelves, now) {
            return render_home_skeleton(is_ultrawide).into_any_element();
        }
        if !has_shelves && self.shelves_load.is_in_flight() {
            let hero_h = if is_ultrawide { 600.0 } else { 540.0 };
            return div()
                .w_full()
                .min_h(px(hero_h))
                .bg(THEME.canvas_base)
                .into_any_element();
        }
        let pad_x = if is_ultrawide { 48.0 } else { 32.0 };
        let still_w = if is_ultrawide { 344.0 } else { 312.0 };
        let poster_w = if is_ultrawide { 200.0 } else { 184.0 };

        let shelves = self
            .shelves_by_placement
            .get(placement)
            .cloned()
            .unwrap_or_default();

        if shelves.is_empty() && self.shelves_error.is_none() {
            let search_btn =
                primary_pill("empty-home-search", "Search Titles", Some(IconName::Search))
                    .on_click(
                        cx.listener(|this, _, _, cx| {
                            this.navigate_to(NavDestination::Discover, cx)
                        }),
                    )
                    .into_any_element();
            let tracker_btn = secondary_pill(
                "empty-home-tracker",
                "Connect Tracker",
                Some(IconName::RefreshCw),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.settings_tab = SettingsTab::Trackers;
                this.settings_open = true;
                cx.notify();
            }))
            .into_any_element();
            return render_empty_home(search_btn, tracker_btn).into_any_element();
        }

        let mut root = div().w_full().pb(px(48.0)).flex().flex_col();

        if let Some(err) = self.shelves_error.clone() {
            let retry = secondary_pill("shelves-retry", "Retry", None)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let seq = this.shelves_load.begin(Instant::now());
                    this.shelves_error = None;
                    if !this.shelves_by_placement.contains_key(placement) {
                        this.schedule_skeleton_reveal(cx);
                    }
                    this.send(WorkerRequest::LoadPlacement { placement, seq });
                    cx.notify();
                }))
                .into_any_element();
            root = root.child(div().px(px(pad_x)).pt(px(20.0)).child(error_banner(
                &err,
                "shelves-retry",
                retry,
            )));
        }

        // Featured Hero Spotlight (first up to 5 items across shelves).
        let featured: Vec<suyori_contracts::suyori::api::v1::CanonicalMedia> = shelves
            .iter()
            .flat_map(|s| s.items.iter())
            .take(5)
            .cloned()
            .collect();
        if !featured.is_empty() {
            let active_idx = self.hero_index % featured.len();
            let hero_media = featured[active_idx].clone();
            let cur_backdrop = backdrop_url(&hero_media);
            let play_media = hero_media.clone();
            let detail_id = hero_media.r#ref.canonical_id.clone();

            let label = hero_play_label(&hero_media);
            let play_cta = if self.current_stream_mode() == StreamSelectionMode::AlwaysChoose {
                primary_pill("hero-play-cta", label, Some(IconName::Play))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.launch_playback_intent(&play_media, None, false, cx);
                    }))
                    .into_any_element()
            } else {
                let ver_media = hero_media.clone();
                let main_btn = primary_split_main("hero-play-cta", label, Some(IconName::Play))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.launch_playback_intent(&play_media, None, false, cx);
                    }))
                    .into_any_element();
                let chevron_btn = primary_split_chevron("hero-versions-chevron")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.launch_playback_intent(&ver_media, None, true, cx);
                    }))
                    .into_any_element();
                primary_split_pill(main_btn, chevron_btn).into_any_element()
            };

            let details_cta = secondary_pill("hero-details-cta", "Details", Some(IconName::Info))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_title_details(detail_id.clone(), cx);
                }))
                .into_any_element();

            let dots: Vec<AnyElement> = (0..featured.len())
                .map(|i| {
                    let prev_bg = cur_backdrop.clone();
                    hero_dot(i, i == active_idx)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_hero_index(i, prev_bg.clone());
                            cx.notify();
                        }))
                        .into_any_element()
                })
                .collect();

            let count = featured.len();
            let prev_bg_l = cur_backdrop.clone();
            let prev = (count > 1).then(|| {
                icon_button("hero-prev", IconName::ChevronLeft, 36.0, false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next_i = (this.hero_index + count - 1) % count;
                        this.set_hero_index(next_i, prev_bg_l.clone());
                        cx.notify();
                    }))
                    .into_any_element()
            });
            let prev_bg_r = cur_backdrop;
            let next = (count > 1).then(|| {
                icon_button("hero-next", IconName::ChevronRight, 36.0, false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next_i = (this.hero_index + 1) % count;
                        this.set_hero_index(next_i, prev_bg_r.clone());
                        cx.notify();
                    }))
                    .into_any_element()
            });

            let (fade_alpha, _) = transition_opacity(
                self.hero_transition_started,
                HERO_CROSSFADE_DURATION,
                now,
                prefers_reduced_motion(),
            );
            root = root.child(render_hero_spotlight(
                &hero_media,
                self.hero_prev_backdrop.as_deref(),
                fade_alpha,
                &self.image_cache,
                is_ultrawide,
                play_cta,
                details_cta,
                dots,
                prev,
                next,
            ));
        }

        // Shelves: Continue Watching (`16:9` stills) first, then `2:3` borderless poster shelves.
        for (s_idx, shelf) in shelves.iter().enumerate() {
            if shelf.items.is_empty() {
                continue;
            }
            let is_cw = is_continue_watching_shelf(shelf);
            let cards: Vec<AnyElement> = shelf
                .items
                .iter()
                .enumerate()
                .map(|(i, media)| {
                    let cid = media.r#ref.canonical_id.clone();
                    if is_cw {
                        let play_m = media.clone();
                        let play_btn = continue_play_circle(format!("cw-play-{s_idx}-{i}"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.launch_playback_intent(&play_m, None, false, cx);
                            }))
                            .into_any_element();
                        continue_watching_card(
                            format!("cw-card-{s_idx}-{i}"),
                            media,
                            still_w,
                            &self.image_cache,
                            play_btn,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_title_details(cid.clone(), cx);
                        }))
                        .into_any_element()
                    } else {
                        poster_card(
                            format!("shelf-{s_idx}-card-{i}"),
                            media,
                            poster_w,
                            &self.image_cache,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_title_details(cid.clone(), cx);
                        }))
                        .into_any_element()
                    }
                })
                .collect();
            root = root.child(render_shelf_section(shelf, pad_x, cards));
        }

        root.into_any_element()
    }

    pub(super) fn render_discover_screen(
        &mut self,
        is_ultrawide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let poster_w = if is_ultrawide { 200.0 } else { 184.0 };
        let search_input = discover_search_box(&self.search_field)
            .on_click(cx.listener(|this, _, _, cx| {
                this.blur_all_fields();
                this.search_field.focused = true;
                cx.notify();
            }))
            .into_any_element();

        let domains = [
            ("All", None),
            ("Anime", Some(MediaDomain::Anime)),
            ("Shows", Some(MediaDomain::Show)),
            ("Movies", Some(MediaDomain::Movie)),
        ];
        let domain_chips: Vec<AnyElement> = domains
            .into_iter()
            .map(|(label, dom)| {
                let active = self.discover_filters.domain == dom;
                discover_domain_chip(label, active)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.discover_filters.domain = dom;
                        let q = this.search_field.value.trim().to_owned();
                        if !q.is_empty() {
                            let seq = this.search_load.begin(Instant::now());
                            if this.search_results.is_empty() {
                                this.schedule_skeleton_reveal(cx);
                            }
                            this.send(WorkerRequest::Search {
                                query: q,
                                domain: dom,
                                seq,
                            });
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        let source_pool: Vec<CanonicalMedia> =
            if !self.search_results.is_empty() || !self.search_field.value.trim().is_empty() {
                self.search_results.clone()
            } else {
                dedup_media_by_id(
                    self.shelves_by_placement
                        .values()
                        .flat_map(|ss| ss.iter().flat_map(|s| s.items.iter())),
                )
            };

        let mut genres: Vec<String> = source_pool
            .iter()
            .flat_map(|m| m.metadata.genres.iter().cloned())
            .collect();
        genres.sort();
        genres.dedup();
        let genre_chips: Vec<AnyElement> = genres
            .into_iter()
            .take(6)
            .map(|g| {
                let active = self
                    .discover_filters
                    .genre
                    .as_deref()
                    .is_some_and(|cur| cur.eq_ignore_ascii_case(&g));
                let g_click = g.clone();
                filter_chip(format!("disc-genre-{g}"), g, active)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if active {
                            this.discover_filters.genre = None;
                        } else {
                            this.discover_filters.genre = Some(g_click.clone());
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        let sort_chip = filter_chip(
            "disc-sort",
            format!("Sort: {}", self.discover_filters.sort.label()),
            self.discover_filters.sort != crate::ui::views::discover_view::DiscoverSort::Relevance,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.discover_filters.sort = this.discover_filters.sort.next();
            cx.notify();
        }))
        .into_any_element();

        let clear_all = (self.discover_filters.active_count() >= 1).then(|| {
            filter_chip("disc-clear-all", "Clear all", false)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.discover_filters.clear();
                    cx.notify();
                }))
                .into_any_element()
        });

        let filtered = self.discover_filters.apply(&source_pool);
        let result_count = filtered.len();
        let cards: Vec<AnyElement> = filtered
            .into_iter()
            .enumerate()
            .map(|(i, media)| {
                let cid = media.r#ref.canonical_id.clone();
                poster_card(format!("disc-card-{i}"), media, poster_w, &self.image_cache)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_title_details(cid.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect();

        let err_el = self.search_error.clone().map(|msg| {
            let retry = secondary_pill("search-retry", "Retry", None)
                .on_click(cx.listener(|this, _, _, cx| {
                    let q = this.search_field.value.trim().to_owned();
                    let seq = this.search_load.begin(Instant::now());
                    if this.search_results.is_empty() {
                        this.schedule_skeleton_reveal(cx);
                    }
                    this.send(WorkerRequest::Search {
                        query: q,
                        domain: this.discover_filters.domain,
                        seq,
                    });
                    cx.notify();
                }))
                .into_any_element();
            error_banner(&msg, "search-retry", retry).into_any_element()
        });

        let show_search_skeleton = self
            .search_load
            .should_show_skeleton(!cards.is_empty(), Instant::now());
        render_discover_view(
            search_input,
            domain_chips,
            genre_chips,
            sort_chip,
            clear_all,
            result_count,
            show_search_skeleton,
            &self.search_field.value,
            err_el,
            cards,
            is_ultrawide,
        )
        .into_any_element()
    }
}

/// Deduplicate media items by `canonical_id` while preserving insertion order.
pub(crate) fn dedup_media_by_id<'a>(
    items: impl Iterator<Item = &'a CanonicalMedia>,
) -> Vec<CanonicalMedia> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for media in items {
        if seen.insert(media.r#ref.canonical_id.as_str()) {
            out.push(media.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::dedup_media_by_id;
    use suyori_contracts::buffa::MessageField;
    use suyori_contracts::suyori::api::v1::CanonicalMedia;
    use suyori_contracts::suyori::common::v1::CanonicalRef;

    fn mk(id: &str) -> CanonicalMedia {
        CanonicalMedia {
            r#ref: MessageField::some(CanonicalRef {
                canonical_id: id.to_owned(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn dedup_media_by_id_preserves_order_and_drops_duplicates() {
        let items = [mk("a"), mk("b"), mk("a"), mk("c"), mk("b")];
        let ids: Vec<String> = dedup_media_by_id(items.iter())
            .into_iter()
            .map(|m| m.r#ref.canonical_id.clone())
            .collect();
        assert_eq!(ids, vec!["a", "b", "c"]);
    }
}
