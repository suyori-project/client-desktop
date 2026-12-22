//! `RootView` render wiring for Title Details inline Status, Score, and Notes popovers.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Context, div, prelude::*, px};
use suyori_contracts::suyori::common::v1::WatchStatus;

use super::root_view::RootView;
use crate::app::LibraryEditInput;
use crate::ui::components::action_pill::filter_chip;
use crate::ui::components::text_input::text_field_box;
use crate::ui::format::{poster_url, watch_status_color, watch_status_label};
use crate::ui::theme::{RADIUS_FULL, THEME, tabular_nums};
use crate::ui::views::detail::title_details::{DetailPopover, detail_popover_card};
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(super) fn edit_detail_status(&mut self, status: WatchStatus, cx: &mut Context<Self>) {
        if let Some(d) = &self.detail.data {
            let cid = d.media.r#ref.canonical_id.clone();
            self.detail.open_popover = None;
            self.send(WorkerRequest::EditLibrary(LibraryEditInput {
                canonical_media_id: cid,
                status: Some(status),
                ..Default::default()
            }));
            cx.notify();
        }
    }

    pub(super) fn render_detail_popover(
        &mut self,
        media: &suyori_contracts::suyori::api::v1::CanonicalMedia,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let pop = self.detail.open_popover?;
        let cid = media.r#ref.canonical_id.clone();
        let inner: AnyElement = match pop {
            DetailPopover::Status => {
                let statuses = [
                    WatchStatus::Watching,
                    WatchStatus::Rewatching,
                    WatchStatus::Paused,
                    WatchStatus::PlanToWatch,
                    WatchStatus::Completed,
                    WatchStatus::Dropped,
                ];
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .children(statuses.into_iter().map(|st| {
                        div()
                            .id(format!("set-status-{}", watch_status_label(st)))
                            .px(px(12.0))
                            .py(px(7.0))
                            .rounded(RADIUS_FULL)
                            .bg(THEME.surface_interactive)
                            .hover(|s| s.bg(THEME.surface_interactive_hover))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(13.0))
                            .text_color(THEME.text_primary)
                            .child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded(RADIUS_FULL)
                                    .bg(watch_status_color(st)),
                            )
                            .child(watch_status_label(st))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_detail_status(st, cx);
                            }))
                    }))
                    .into_any_element()
            }
            DetailPopover::Score => {
                let presets = [100u32, 90, 80, 70, 60, 50];
                let cid_clear = cid.clone();
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .children(presets.into_iter().map(|val| {
                        let cid_set = cid.clone();
                        filter_chip(
                            format!("score-preset-{val}"),
                            format!("{val}%"),
                            self.detail.draft_score == val,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.detail.draft_score = val;
                            this.detail.open_popover = None;
                            this.send(WorkerRequest::EditLibrary(LibraryEditInput {
                                canonical_media_id: cid_set.clone(),
                                score_normalized: Some(Some(val)),
                                ..Default::default()
                            }));
                            cx.notify();
                        }))
                    }))
                    .child(
                        filter_chip("score-clear", "Clear", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.detail.open_popover = None;
                                this.send(WorkerRequest::EditLibrary(LibraryEditInput {
                                    canonical_media_id: cid_clear.clone(),
                                    score_normalized: Some(None),
                                    ..Default::default()
                                }));
                                cx.notify();
                            },
                        )),
                    )
                    .into_any_element()
            }
            DetailPopover::EditNotes => {
                let cid_save = cid.clone();
                let cid_del = cid.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(THEME.text_secondary)
                                    .child("Episodes watched"),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(filter_chip("prog-dec", "-1", false).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.detail.draft_progress =
                                                this.detail.draft_progress.saturating_sub(1);
                                            cx.notify();
                                        }),
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(14.0))
                                            .font_features(tabular_nums())
                                            .text_color(THEME.text_primary)
                                            .child(self.detail.draft_progress.to_string()),
                                    )
                                    .child(filter_chip("prog-inc", "+1", false).on_click(
                                        cx.listener(|this, _, _, cx| {
                                            this.detail.draft_progress += 1;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        text_field_box("detail-notes-input", &self.notes_field, None).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.blur_all_fields();
                                this.notes_field.focused = true;
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                filter_chip("detail-remove-lib", "Remove from Library", false)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.detail.open_popover = None;
                                        this.send(WorkerRequest::DeleteLibrary(cid_del.clone()));
                                        cx.notify();
                                    })),
                            )
                            .child(filter_chip("detail-save-notes", "Save", true).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.detail.open_popover = None;
                                    this.notes_field.focused = false;
                                    this.send(WorkerRequest::EditLibrary(LibraryEditInput {
                                        canonical_media_id: cid_save.clone(),
                                        progress_count: Some(this.detail.draft_progress),
                                        notes: Some(this.notes_field.value.clone()),
                                        ..Default::default()
                                    }));
                                    cx.notify();
                                }),
                            )),
                    )
                    .into_any_element()
            }
        };
        Some(detail_popover_card(inner).into_any_element())
    }

    /// Resolve a cached poster URL for a related media item from known shelves/library/search.
    pub(super) fn lookup_poster_url(&self, canonical_id: &str) -> Option<String> {
        self.library
            .items
            .iter()
            .find(|it| it.media.r#ref.canonical_id == canonical_id)
            .and_then(|it| poster_url(&it.media))
            .or_else(|| {
                self.shelves_by_placement
                    .values()
                    .flatten()
                    .flat_map(|s| s.items.iter())
                    .find(|m| m.r#ref.canonical_id == canonical_id)
                    .and_then(poster_url)
            })
            .or_else(|| {
                self.search_results
                    .iter()
                    .find(|m| m.r#ref.canonical_id == canonical_id)
                    .and_then(poster_url)
            })
    }
}
