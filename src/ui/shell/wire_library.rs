//! `RootView` render wiring for Personal Library and Conditional Conflict Resolution Drawer.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{AnyElement, Context, div, prelude::*, px};
use suyori_contracts::suyori::common::v1::{ConflictPolicy, MediaDomain};

use super::nav_rail::NavDestination;
use super::root_view::RootView;
use crate::ui::components::action_pill::{
    error_banner, filter_chip, icon_button, primary_pill, secondary_pill,
};
use crate::ui::components::poster_card::poster_card;
use crate::ui::components::text_input::text_field_box;
use crate::ui::format::pick_title;
use crate::ui::icons::IconName;
use crate::ui::theme::THEME;
use crate::ui::views::library_view::{
    LibraryTab, conflict_count_pill, library_sync_button, library_tab_button,
    render_conflict_drawer, render_conflict_row, render_library_view,
};
use crate::ui::views::settings_modal::SettingsTab;
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(crate) fn load_library(&mut self, cx: &mut Context<Self>) {
        if self.library.items.is_empty()
            && let Some(pid) = self.active_profile_id.as_deref()
            && let Some(cached) = self
                .profile_caches
                .for_profile(pid)
                .and_then(|c| c.library_items.clone())
        {
            self.library.items = cached;
        }
        let seq = self.library.load.begin(Instant::now());
        self.library.error = None;
        if self.library.items.is_empty() {
            self.schedule_skeleton_reveal(cx);
        }
        self.send(WorkerRequest::ListLibrary {
            domain: None,
            statuses: Vec::new(),
            seq,
        });
        self.send(WorkerRequest::ListConflicts);
    }

    pub(super) fn render_library_screen(
        &mut self,
        is_ultrawide: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let poster_w = if is_ultrawide { 200.0 } else { 184.0 };
        let filter_input = text_field_box(
            "lib-filter-input",
            &self.library_filter_field,
            Some(IconName::Search),
        )
        .h(px(36.0))
        .on_click(cx.listener(|this, _, _, cx| {
            this.blur_all_fields();
            this.library_filter_field.focused = true;
            cx.notify();
        }))
        .into_any_element();

        let sort_btn = filter_chip(
            "lib-sort-btn",
            format!("Sort: {}", self.library.sort.label()),
            false,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            this.library.sort = this.library.sort.next();
            cx.notify();
        }))
        .into_any_element();

        let conflict_count = self.library.conflicts.len();
        let conflict_pill = (conflict_count > 0).then(|| {
            conflict_count_pill(conflict_count)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.library.conflicts_drawer_open = true;
                    cx.notify();
                }))
                .into_any_element()
        });

        let sync_btn = library_sync_button(self.library.syncing)
            .on_click(cx.listener(|this, _, _, cx| {
                this.library.syncing = true;
                this.send(WorkerRequest::TriggerSync);
                cx.notify();
            }))
            .into_any_element();

        let tabs: Vec<AnyElement> = LibraryTab::ALL
            .into_iter()
            .map(|tab| {
                let count = self.library.count_for_tab(tab);
                library_tab_button(tab, count, self.library.tab == tab)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.library.tab = tab;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        let domains = [
            ("All", None),
            ("Anime", Some(MediaDomain::Anime)),
            ("Shows", Some(MediaDomain::Show)),
            ("Movies", Some(MediaDomain::Movie)),
        ];
        let domain_chips: Vec<AnyElement> = domains
            .into_iter()
            .map(|(label, dom)| {
                filter_chip(
                    format!("lib-dom-{label}"),
                    label,
                    self.library.domain == dom,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.library.domain = dom;
                    cx.notify();
                }))
                .into_any_element()
            })
            .collect();

        let visible: Vec<_> = self
            .library
            .visible_items(&self.library_filter_field.value)
            .into_iter()
            .cloned()
            .collect();

        let show_skeleton = self
            .library
            .load
            .should_show_skeleton(!self.library.items.is_empty(), Instant::now());
        let empty_state = if visible.is_empty() && !self.library.load.is_in_flight() {
            if self.library.items.is_empty() {
                Some(
                    div()
                        .w_full()
                        .py(px(80.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(14.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .text_color(THEME.text_secondary)
                                .child("Your library is empty. Browse titles or connect a tracker to import your list."),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(10.0))
                                .child(
                                    primary_pill("lib-empty-discover", "Discover Titles", None)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.navigate_to(NavDestination::Discover, cx);
                                        })),
                                )
                                .child(
                                    secondary_pill("lib-empty-tracker", "Connect Tracker", None)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings_tab = SettingsTab::Trackers;
                                            this.settings_open = true;
                                            cx.notify();
                                        })),
                                ),
                        )
                        .into_any_element(),
                )
            } else {
                Some(
                    div()
                        .w_full()
                        .py(px(80.0))
                        .flex()
                        .justify_center()
                        .text_size(px(14.0))
                        .text_color(THEME.text_tertiary)
                        .child(format!("No titles in {}.", self.library.tab.label()))
                        .into_any_element(),
                )
            }
        } else {
            None
        };

        let cards: Vec<AnyElement> = visible
            .iter()
            .enumerate()
            .map(|(i, item)| {
                let cid = item.media.r#ref.canonical_id.clone();
                poster_card(
                    format!("lib-card-{i}"),
                    &item.media,
                    poster_w,
                    &self.image_cache,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_title_details(cid.clone(), cx);
                }))
                .into_any_element()
            })
            .collect();

        let err_el = self.library.error.clone().map(|msg| {
            let retry = secondary_pill("lib-retry", "Retry", None)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.load_library(cx);
                    cx.notify();
                }))
                .into_any_element();
            error_banner(&msg, "lib-retry", retry).into_any_element()
        });

        render_library_view(
            show_skeleton,
            filter_input,
            sort_btn,
            conflict_pill,
            sync_btn,
            tabs,
            domain_chips,
            err_el,
            cards,
            empty_state,
            is_ultrawide,
        )
        .into_any_element()
    }

    pub(super) fn render_conflicts_overlay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let close_btn = icon_button("conflict-close", IconName::X, 34.0, false)
            .on_click(cx.listener(|this, _, _, cx| {
                this.library.conflicts_drawer_open = false;
                cx.notify();
            }))
            .into_any_element();

        let conflicts = self.library.conflicts.clone();
        let rows: Vec<AnyElement> = conflicts
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let title_name = c
                    .media
                    .as_option()
                    .and_then(|r| {
                        self.library
                            .items
                            .iter()
                            .find(|it| it.media.r#ref.canonical_id == r.canonical_id)
                            .map(|it| pick_title(&it.media.metadata.titles))
                    })
                    .unwrap_or_else(|| "Library title".to_owned());
                let id_local = c.conflict_id.clone();
                let id_remote = c.conflict_id.clone();
                let id_merge = c.conflict_id.clone();
                let keep_btn = filter_chip(format!("cf-local-{i}"), "Keep mine", false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(WorkerRequest::ResolveConflict {
                            conflict_id: id_local.clone(),
                            policy: ConflictPolicy::PreferLocal,
                        });
                        cx.notify();
                    }))
                    .into_any_element();
                let tracker_btn = filter_chip(format!("cf-remote-{i}"), "Use tracker", false)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(WorkerRequest::ResolveConflict {
                            conflict_id: id_remote.clone(),
                            policy: ConflictPolicy::PreferRemote,
                        });
                        cx.notify();
                    }))
                    .into_any_element();
                let merge_btn = filter_chip(format!("cf-merge-{i}"), "Merge", true)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(WorkerRequest::ResolveConflict {
                            conflict_id: id_merge.clone(),
                            policy: ConflictPolicy::NonRegressiveMerge,
                        });
                        cx.notify();
                    }))
                    .into_any_element();
                render_conflict_row(c, &title_name, keep_btn, tracker_btn, merge_btn)
                    .into_any_element()
            })
            .collect();

        div()
            .id("conflict-drawer-backdrop")
            .absolute()
            .inset_0()
            .bg(THEME.modal_backdrop)
            .flex()
            .justify_end()
            .on_click(cx.listener(|this, _, _, cx| {
                this.library.conflicts_drawer_open = false;
                cx.notify();
            }))
            .child(render_conflict_drawer(close_btn, rows))
            .into_any_element()
    }
}
