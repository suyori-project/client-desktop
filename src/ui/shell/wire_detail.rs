//! `RootView` render wiring for Separated Title Details and visual `16:9` Episode Grid.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::StreamSelectionMode;
use suyori_contracts::suyori::common::v1::MediaDomain;

use super::root_view::RootView;
use crate::ui::components::action_pill::{
    error_banner, filter_chip, icon_button, primary_pill, primary_split_chevron,
    primary_split_main, primary_split_pill, secondary_pill,
};
use crate::ui::format::pick_synopsis;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{RADIUS_LG, RADIUS_MD, THEME, shadow_popover};
use crate::ui::views::detail::episode_grid::{
    available_seasons, episode_more_btn, episode_visual_state, render_episode_card,
    render_episode_section,
};
use crate::ui::views::detail::title_details::{
    DetailPopover, detail_primary_cta_label, next_unwatched_episode, relation_card,
    render_detail_skeleton, render_title_details, score_pill_button, status_dropdown_pill,
};
use crate::ui::views::library_view::conflict_count_pill;
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(super) fn render_detail_screen(
        &mut self,
        is_ultrawide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = Instant::now();
        let has_data = self.detail.data.is_some();
        if self.detail.load.should_show_skeleton(has_data, now) {
            return render_detail_skeleton(is_ultrawide).into_any_element();
        }
        if !has_data && self.detail.load.is_in_flight() {
            // Fast load (< 150ms): reserve matching hero band height without flashing skeletons.
            let hero_h = if is_ultrawide { 500.0 } else { 440.0 };
            return div()
                .w_full()
                .min_h(px(hero_h))
                .bg(THEME.canvas_base)
                .into_any_element();
        }
        let Some(details) = self.detail.data.clone() else {
            let msg = self
                .detail
                .error
                .clone()
                .unwrap_or_else(|| "Couldn't load title details.".to_owned());
            let back = secondary_pill("detail-err-back", "Back", Some(IconName::ArrowLeft))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.go_back_to_browse(cx);
                }))
                .into_any_element();
            return div()
                .p(px(32.0))
                .child(error_banner(&msg, "detail-err-back", back))
                .into_any_element();
        };

        let media = details.media.clone();
        let next_ep = next_unwatched_episode(&details).cloned();
        let next_ep_id = next_ep
            .as_ref()
            .map(|e| e.episode_ref.canonical_episode_id.clone());

        let back_btn = icon_button("detail-back", IconName::ArrowLeft, 36.0, false)
            .on_click(cx.listener(|this, _, _, cx| {
                this.go_back_to_browse(cx);
            }))
            .into_any_element();

        let play_media = media.clone();
        let play_ep = next_ep.clone();
        let cta_label = detail_primary_cta_label(&details);
        let primary_cta = if self.current_stream_mode() == StreamSelectionMode::AlwaysChoose {
            primary_pill("detail-primary-play", cta_label, Some(IconName::Play))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.launch_playback_intent(&play_media, play_ep.as_ref(), false, cx);
                }))
                .into_any_element()
        } else {
            let ver_media = media.clone();
            let ver_ep = next_ep.clone();
            let main_btn =
                primary_split_main("detail-primary-play", cta_label, Some(IconName::Play))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.launch_playback_intent(&play_media, play_ep.as_ref(), false, cx);
                    }))
                    .into_any_element();
            let chevron_btn = primary_split_chevron("detail-versions-chevron")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.launch_playback_intent(&ver_media, ver_ep.as_ref(), true, cx);
                }))
                .into_any_element();
            primary_split_pill(main_btn, chevron_btn).into_any_element()
        };

        let cur_status = media
            .profile_entry
            .as_option()
            .and_then(|e| e.status.as_known());
        let status_pill = status_dropdown_pill(cur_status)
            .on_click(cx.listener(|this, _, _, cx| {
                this.detail.open_popover =
                    if this.detail.open_popover == Some(DetailPopover::Status) {
                        None
                    } else {
                        Some(DetailPopover::Status)
                    };
                cx.notify();
            }))
            .into_any_element();

        let cur_score = media
            .profile_entry
            .as_option()
            .and_then(|e| e.score_normalized);
        let score_pill = score_pill_button(cur_score)
            .on_click(cx.listener(|this, _, _, cx| {
                this.detail.open_popover = if this.detail.open_popover == Some(DetailPopover::Score)
                {
                    None
                } else {
                    Some(DetailPopover::Score)
                };
                cx.notify();
            }))
            .into_any_element();

        let edit_btn = icon_button(
            "detail-edit-notes",
            IconName::SlidersHorizontal,
            44.0,
            self.detail.open_popover == Some(DetailPopover::EditNotes),
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.detail.open_popover = if this.detail.open_popover == Some(DetailPopover::EditNotes)
            {
                None
            } else {
                Some(DetailPopover::EditNotes)
            };
            cx.notify();
        }))
        .into_any_element();

        // Only show "More" when synopsis genuinely exceeds the 3-line clamp (~265 chars at 660px).
        let show_syn_toggle = pick_synopsis(&media.metadata.synopses)
            .is_some_and(|s| s.chars().count() > 265 || s.lines().count() > 3);
        let synopsis_toggle = show_syn_toggle.then(|| {
            div()
                .id("detail-synopsis-toggle")
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(THEME.brand_accent)
                .cursor_pointer()
                .child(if self.detail.synopsis_expanded {
                    "Less"
                } else {
                    "More"
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.detail.synopsis_expanded = !this.detail.synopsis_expanded;
                    cx.notify();
                }))
                .into_any_element()
        });

        let active_popover = self.render_detail_popover(&media, cx);

        let title_conflicts = self
            .library
            .conflicts
            .iter()
            .filter(|c| {
                c.media
                    .as_option()
                    .is_some_and(|r| r.canonical_id == media.r#ref.canonical_id)
            })
            .count();
        let conflict_banner = (title_conflicts > 0).then(|| {
            conflict_count_pill(title_conflicts)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.library.conflicts_drawer_open = true;
                    cx.notify();
                }))
                .into_any_element()
        });

        // Episodes section (omitted for standalone Movies).
        let is_movie = media.r#ref.domain.as_known() == Some(MediaDomain::Movie);
        let episodes_section = (!is_movie && !details.episodes.is_empty()).then(|| {
            let seasons = available_seasons(&details.episodes);
            let active_season = if seasons.len() > 1 {
                self.detail
                    .selected_season
                    .or_else(|| seasons.first().copied())
            } else {
                None
            };
            let season_tabs: Vec<AnyElement> = if seasons.len() > 1 {
                seasons
                    .iter()
                    .map(|&s| {
                        let label = if s == 0 {
                            "Specials".to_owned()
                        } else {
                            format!("Season {s}")
                        };
                        filter_chip(format!("season-tab-{s}"), label, active_season == Some(s))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.detail.selected_season = Some(s);
                                cx.notify();
                            }))
                            .into_any_element()
                    })
                    .collect()
            } else {
                Vec::new()
            };

            let mut eps: Vec<_> = details
                .episodes
                .iter()
                .filter(|ep| active_season.is_none_or(|s| ep.episode_ref.season_number == Some(s)))
                .filter(|ep| {
                    if !self.detail.unwatched_only {
                        return true;
                    }
                    !episode_visual_state(&details, ep, next_ep_id.as_deref()).watched
                })
                .cloned()
                .collect();
            if self.detail.reverse_episodes {
                eps.reverse();
            }

            let sort_btn = filter_chip(
                "ep-sort",
                if self.detail.reverse_episodes {
                    "Newest first"
                } else {
                    "Oldest first"
                },
                false,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.detail.reverse_episodes = !this.detail.reverse_episodes;
                cx.notify();
            }))
            .into_any_element();

            let unwatched_btn = (details.episodes.len() > 12).then(|| {
                filter_chip("ep-unwatched", "Unwatched", self.detail.unwatched_only)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.detail.unwatched_only = !this.detail.unwatched_only;
                        cx.notify();
                    }))
                    .into_any_element()
            });

            let card_w = if is_ultrawide { 740.0 } else { 640.0 };
            let ep_cards: Vec<AnyElement> = eps
                .iter()
                .enumerate()
                .map(|(i, ep)| {
                    let vis = episode_visual_state(&details, ep, next_ep_id.as_deref());
                    let ep_id = ep.episode_ref.canonical_episode_id.clone();
                    let m_play = media.clone();
                    let ep_play = ep.clone();
                    let m_ver = media.clone();
                    let ep_ver = ep.clone();
                    let ep_menu_id = ep_id.clone();
                    let menu_open =
                        self.detail.open_episode_menu.as_deref() == Some(ep_id.as_str());

                    let more_btn = episode_more_btn(i)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.detail.open_episode_menu = if menu_open {
                                None
                            } else {
                                Some(ep_menu_id.clone())
                            };
                            cx.notify();
                        }))
                        .into_any_element();

                    let overflow_menu = menu_open.then(|| {
                        let cid = media.r#ref.canonical_id.clone();
                        let toggle_ep_id = ep_id.clone();
                        let next_watched = !vis.watched;
                        div()
                            .absolute()
                            .top(px(44.0))
                            .right(px(12.0))
                            .w(px(184.0))
                            .p(px(6.0))
                            .rounded(RADIUS_LG)
                            .bg(THEME.surface_overlay)
                            .border_1()
                            .border_color(THEME.border_default)
                            .shadow(shadow_popover())
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .id(format!("ep-choose-ver-{i}"))
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(RADIUS_MD)
                                    .hover(|s| s.bg(THEME.surface_interactive))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(12.0))
                                    .text_color(THEME.text_primary)
                                    .child(icon(IconName::Layers, 14.0, THEME.text_secondary))
                                    .child("Choose version")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.detail.open_episode_menu = None;
                                        this.launch_playback_intent(
                                            &m_ver,
                                            Some(&ep_ver),
                                            true,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                div()
                                    .id(format!("ep-mark-{i}"))
                                    .px(px(10.0))
                                    .py(px(7.0))
                                    .rounded(RADIUS_MD)
                                    .hover(|s| s.bg(THEME.surface_interactive))
                                    .cursor_pointer()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .text_size(px(12.0))
                                    .text_color(THEME.text_primary)
                                    .child(icon(IconName::Check, 14.0, THEME.text_secondary))
                                    .child(if vis.watched {
                                        "Mark as unwatched"
                                    } else {
                                        "Mark as watched"
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.detail.open_episode_menu = None;
                                        this.send(WorkerRequest::MarkEpisodeWatched {
                                            media_id: cid.clone(),
                                            episode_id: toggle_ep_id.clone(),
                                            watched: next_watched,
                                        });
                                        cx.notify();
                                    })),
                            )
                            .into_any_element()
                    });

                    render_episode_card(
                        i,
                        &media,
                        ep,
                        &vis,
                        card_w,
                        &self.image_cache,
                        more_btn,
                        overflow_menu,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.launch_playback_intent(&m_play, Some(&ep_play), false, cx);
                    }))
                    .into_any_element()
                })
                .collect();

            render_episode_section(
                details.episodes.len(),
                season_tabs,
                sort_btn,
                unwatched_btn,
                ep_cards,
            )
            .into_any_element()
        });

        let relation_cards: Vec<AnyElement> = details
            .relations
            .iter()
            .enumerate()
            .map(|(i, rel)| {
                let target_id = rel.target.canonical_id.clone();
                let poster = self.lookup_poster_url(&target_id);
                relation_card(i, rel, poster.as_deref(), &self.image_cache)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_title_details(target_id.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect();

        render_title_details(
            &details,
            &self.detail,
            &self.image_cache,
            is_ultrawide,
            back_btn,
            primary_cta,
            status_pill,
            score_pill,
            edit_btn,
            synopsis_toggle,
            active_popover,
            conflict_banner,
            episodes_section,
            relation_cards,
        )
        .into_any_element()
    }
}
