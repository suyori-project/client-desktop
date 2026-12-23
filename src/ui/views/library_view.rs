//! Personal Library view with Status tabs, Domain chips, Borderless `2:3` Poster Grid,
//! quiet Sync icon button, and conditional Conflict Resolution Drawer (ONLY visible when
//! unresolved conflicts > 0).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::{CanonicalMedia, LibraryEntry, SyncConflict};
use suyori_contracts::suyori::common::v1::{MediaDomain, WatchStatus};

use crate::ui::components::action_pill::{icon_button, skeleton_box};
use crate::ui::format::pick_title;
use crate::ui::icons::IconName;
use crate::ui::stability::DeferredLoad;
use crate::ui::theme::{THEME, tabular_nums};

/// Five top-level Library status tabs (`Watching` includes `Rewatching`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LibraryTab {
    #[default]
    Watching,
    OnHold,
    PlanToWatch,
    Completed,
    Dropped,
}

impl LibraryTab {
    pub(crate) const ALL: [Self; 5] = [
        Self::Watching,
        Self::OnHold,
        Self::PlanToWatch,
        Self::Completed,
        Self::Dropped,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Watching => "Watching",
            Self::OnHold => "On Hold",
            Self::PlanToWatch => "Plan to Watch",
            Self::Completed => "Completed",
            Self::Dropped => "Dropped",
        }
    }

    pub(crate) fn matches_status(self, status: Option<WatchStatus>) -> bool {
        match self {
            Self::Watching => matches!(
                status,
                Some(WatchStatus::Watching | WatchStatus::Rewatching)
            ),
            Self::OnHold => matches!(status, Some(WatchStatus::Paused)),
            Self::PlanToWatch => matches!(status, Some(WatchStatus::PlanToWatch)),
            Self::Completed => matches!(status, Some(WatchStatus::Completed)),
            Self::Dropped => matches!(status, Some(WatchStatus::Dropped)),
        }
    }
}

/// Sort modes for Library entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LibrarySort {
    #[default]
    RecentlyUpdated,
    TitleAsc,
    ScoreDesc,
    ProgressDesc,
}

impl LibrarySort {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::RecentlyUpdated => "Recently updated",
            Self::TitleAsc => "Title A–Z",
            Self::ScoreDesc => "Score",
            Self::ProgressDesc => "Progress",
        }
    }

    pub(crate) const fn next(self) -> Self {
        match self {
            Self::RecentlyUpdated => Self::TitleAsc,
            Self::TitleAsc => Self::ScoreDesc,
            Self::ScoreDesc => Self::ProgressDesc,
            Self::ProgressDesc => Self::RecentlyUpdated,
        }
    }
}

/// Paired library entry and its canonical media projection.
#[derive(Clone)]
pub(crate) struct LibraryItem {
    pub entry: LibraryEntry,
    pub media: CanonicalMedia,
}

/// Interactive state for the Library screen and conditional Conflict Drawer.
#[derive(Default)]
pub(crate) struct LibraryState {
    pub tab: LibraryTab,
    pub domain: Option<MediaDomain>,
    pub sort: LibrarySort,
    pub items: Vec<LibraryItem>,
    pub conflicts: Vec<SyncConflict>,
    pub conflicts_drawer_open: bool,
    pub load: DeferredLoad,
    pub syncing: bool,
    pub error: Option<String>,
}

impl LibraryState {
    /// Count entries in a given status tab across the active domain filter.
    pub(crate) fn count_for_tab(&self, tab: LibraryTab) -> usize {
        self.items
            .iter()
            .filter(|item| {
                let dom_ok = self
                    .domain
                    .is_none_or(|d| item.media.r#ref.domain.as_known() == Some(d));
                dom_ok && tab.matches_status(item.entry.status.as_known())
            })
            .count()
    }

    /// Filter and sort library items for the active tab, domain, and search query.
    pub(crate) fn visible_items(&self, filter_text: &str) -> Vec<&LibraryItem> {
        let needle = filter_text.trim().to_ascii_lowercase();
        let mut out: Vec<&LibraryItem> = self
            .items
            .iter()
            .filter(|item| {
                if !self.tab.matches_status(item.entry.status.as_known()) {
                    return false;
                }
                if let Some(d) = self.domain
                    && item.media.r#ref.domain.as_known() != Some(d)
                {
                    return false;
                }
                if !needle.is_empty() {
                    let title = pick_title(&item.media.metadata.titles).to_ascii_lowercase();
                    if !title.contains(&needle) {
                        return false;
                    }
                }
                true
            })
            .collect();

        match self.sort {
            LibrarySort::RecentlyUpdated => {
                out.sort_by(|a, b| {
                    let ta = a.entry.updated_at.as_option().map_or(0, |t| t.seconds);
                    let tb = b.entry.updated_at.as_option().map_or(0, |t| t.seconds);
                    tb.cmp(&ta)
                });
            }
            LibrarySort::TitleAsc => {
                out.sort_by(|a, b| {
                    pick_title(&a.media.metadata.titles)
                        .to_lowercase()
                        .cmp(&pick_title(&b.media.metadata.titles).to_lowercase())
                });
            }
            LibrarySort::ScoreDesc => {
                out.sort_by_key(|a| std::cmp::Reverse(a.entry.score_normalized));
            }
            LibrarySort::ProgressDesc => {
                out.sort_by_key(|a| std::cmp::Reverse(a.entry.progress_count));
            }
        }
        out
    }

    /// Immediately apply an optimistic/server `LibraryEntry` update without requiring reload.
    pub(crate) fn upsert_entry(&mut self, updated: LibraryEntry) {
        let media_id = updated
            .media
            .as_option()
            .map(|r| r.canonical_id.as_str())
            .unwrap_or("");
        if let Some(slot) = self
            .items
            .iter_mut()
            .find(|item| item.media.r#ref.canonical_id == media_id)
        {
            slot.entry = updated.clone();
            slot.media.profile_entry = suyori_contracts::buffa::MessageField::some(updated);
        }
    }

    /// Immediately remove a deleted entry from local cache.
    pub(crate) fn remove_entry(&mut self, canonical_media_id: &str) {
        self.items
            .retain(|item| item.media.r#ref.canonical_id != canonical_media_id);
    }
}

/// Render the Library header, status tabs, domain chips, and borderless poster grid.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_library_view(
    show_skeleton: bool,
    filter_input: AnyElement,
    sort_btn: AnyElement,
    conflict_pill: Option<AnyElement>,
    sync_btn: AnyElement,
    tab_elements: Vec<AnyElement>,
    domain_chips: Vec<AnyElement>,
    error_banner: Option<AnyElement>,
    cards: Vec<AnyElement>,
    empty_state: Option<AnyElement>,
    is_ultrawide: bool,
) -> Div {
    let pad_x = if is_ultrawide { 48.0 } else { 32.0 };
    let poster_w: f32 = if is_ultrawide { 200.0 } else { 184.0 };
    let poster_h = (poster_w * 1.5).round();

    let right_tools = div()
        .id("library-header-tools")
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(div().w(px(220.0)).child(filter_input))
        .child(sort_btn)
        .child(sync_btn);

    let body: AnyElement = if show_skeleton {
        div()
            .flex()
            .flex_wrap()
            .gap_x(px(16.0))
            .gap_y(px(22.0))
            .children((0..12).map(|_| {
                div()
                    .w(px(poster_w))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(skeleton_box(poster_w, poster_h))
                    .child(skeleton_box(poster_w * 0.75, 16.0))
                    .child(skeleton_box(poster_w * 0.5, 14.0))
            }))
            .into_any_element()
    } else if let Some(empty) = empty_state {
        empty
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

    let mut left_header = div().flex().items_center().gap(px(12.0)).child(
        div()
            .text_size(px(24.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(THEME.text_primary)
            .child("Library"),
    );
    // Keep late-arriving conflict pill in the left title group so right-side controls never shift.
    if let Some(pill) = conflict_pill {
        left_header = left_header.child(pill);
    }

    let mut root = div()
        .w_full()
        .px(px(pad_x))
        .py(px(24.0))
        .flex()
        .flex_col()
        .gap(px(16.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .child(left_header)
                .child(right_tools),
        )
        .child(
            div()
                .w_full()
                .border_b_1()
                .border_color(THEME.border_subtle)
                .flex()
                .items_center()
                .gap(px(24.0))
                .children(tab_elements),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .children(domain_chips),
        );

    if let Some(err) = error_banner {
        root = root.child(err);
    }

    root.child(div().pt(px(6.0)).child(body))
}

/// Build one status tab button with active bottom underline and tabular count.
pub(crate) fn library_tab_button(
    tab: LibraryTab,
    count: usize,
    active: bool,
) -> gpui::Stateful<Div> {
    let mut el = div()
        .id(format!("lib-tab-{}", tab.label()))
        .pb(px(10.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(6.0))
        .border_b_2()
        .border_color(if active {
            THEME.text_primary
        } else {
            gpui::rgba(0x0000_0000)
        });
    el = el
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(if active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if active {
                    THEME.text_primary
                } else {
                    THEME.text_secondary
                })
                .child(tab.label()),
        )
        .child(
            div()
                .text_size(px(12.0))
                .font_features(tabular_nums())
                .text_color(THEME.text_tertiary)
                .child(count.to_string()),
        );
    el
}

/// Quiet Sync icon button for the Library header.
pub(crate) fn library_sync_button(syncing: bool) -> gpui::Stateful<Div> {
    icon_button("library-sync-btn", IconName::RefreshCw, 36.0, syncing)
}

pub(crate) use super::conflict_drawer::{
    conflict_count_pill, render_conflict_drawer, render_conflict_row,
};
