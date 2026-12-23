//! High-density dark frosted Stream Version Selector sheet (`760px`) powered by
//! read-only `ListPlaybackOptions`.
//!
//! Features a crisp sticky header (title, episode code, version count, well-spaced
//! Refresh + Close buttons — zero clipped header artwork banner), `Resume | From the start`
//! toggle, discriminating Quick Filters, 4-tier scannable `StreamRow`, `acquisition_allowed`
//! guardrail, and non-blocking `Cache & Play` progress.

#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::time::Instant;

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::RankedStreamOption;
use suyori_contracts::suyori::common::v1::{CacheProgress, DeliveryMode, HdrProfile};
use suyori_contracts::suyori::plugin::v1::AvailabilityState;

use crate::ui::components::action_pill::{frosted_modal_shell, skeleton_box};
use crate::ui::stability::DeferredLoad;
use crate::ui::theme::{THEME, tabular_nums};

/// Quick filter toggles shown only when >=1 option matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StreamQuickFilter {
    Uhd4k,
    FullHd1080p,
    Cached,
    DualAudio,
    Hdr,
    NoDv,
    Subbed,
    DirectPlay,
}

impl StreamQuickFilter {
    pub(crate) const ALL: [Self; 8] = [
        Self::Uhd4k,
        Self::FullHd1080p,
        Self::Cached,
        Self::DualAudio,
        Self::Hdr,
        Self::NoDv,
        Self::Subbed,
        Self::DirectPlay,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Uhd4k => "4K",
            Self::FullHd1080p => "1080p",
            Self::Cached => "Cached",
            Self::DualAudio => "Dual Audio",
            Self::Hdr => "HDR",
            Self::NoDv => "No DV",
            Self::Subbed => "Subbed",
            Self::DirectPlay => "Direct Play",
        }
    }

    pub(crate) fn matches(self, opt: &RankedStreamOption) -> bool {
        match self {
            Self::Uhd4k => opt.height.is_some_and(|h| h >= 2160),
            Self::FullHd1080p => opt.height.is_some_and(|h| (1080..2160).contains(&h)),
            Self::Cached => is_cached_or_direct(opt),
            Self::DualAudio => opt.dual_audio == Some(true),
            Self::Hdr => matches!(
                opt.hdr_profile.and_then(|h| h.as_known()),
                Some(
                    HdrProfile::Hdr10
                        | HdrProfile::Hdr10Plus
                        | HdrProfile::DolbyVision
                        | HdrProfile::Hlg
                )
            ),
            Self::NoDv => {
                opt.hdr_profile.and_then(|h| h.as_known()) != Some(HdrProfile::DolbyVision)
            }
            Self::Subbed => {
                !opt.subtitle_languages.is_empty()
                    || opt.badges.iter().any(|b| b.eq_ignore_ascii_case("ass"))
            }
            #[allow(deprecated)]
            Self::DirectPlay => matches!(
                opt.predicted_mode.as_known(),
                Some(DeliveryMode::DirectRedirect | DeliveryMode::DirectStream)
            ),
        }
    }
}

/// Interactive state for the Stream Version Selector modal.
#[derive(Clone, Default)]
pub(crate) struct StreamSelectorState {
    pub open: bool,
    pub opened_at: Option<Instant>,
    pub canonical_media_id: String,
    pub canonical_episode_id: Option<String>,
    pub title: String,
    pub subtitle: String,
    pub resume_seconds: Option<f64>,
    pub start_from_beginning: bool,
    pub active_option_id: Option<String>,
    pub options: Vec<RankedStreamOption>,
    pub active_filters: HashSet<StreamQuickFilter>,
    pub load: DeferredLoad,
    pub error: Option<String>,
    pub acquiring_option_id: Option<String>,
    pub cache_progress: Option<CacheProgress>,
}

impl StreamSelectorState {
    /// Return options permitted by the `acquisition_allowed` guardrail.
    pub(crate) fn permitted_options(&self) -> Vec<&RankedStreamOption> {
        self.options
            .iter()
            .filter(|opt| is_cached_or_direct(opt) || opt.acquisition_allowed)
            .collect()
    }

    /// Return discriminating quick filters (`0 < matches < total`, omitted when `<= 2` options).
    pub(crate) fn available_filters(&self) -> Vec<StreamQuickFilter> {
        let permitted = self.permitted_options();
        let total = permitted.len();
        if total <= 2 && self.active_filters.is_empty() {
            return Vec::new();
        }
        StreamQuickFilter::ALL
            .into_iter()
            .filter(|f| {
                if self.active_filters.contains(f) {
                    return true;
                }
                let matches = permitted.iter().filter(|o| f.matches(o)).count();
                matches > 0 && matches < total
            })
            .collect()
    }

    /// Return permitted options matching all currently selected quick filters.
    pub(crate) fn filtered_options(&self) -> Vec<&RankedStreamOption> {
        self.permitted_options()
            .into_iter()
            .filter(|opt| self.active_filters.iter().all(|f| f.matches(opt)))
            .collect()
    }

    /// Effective resume position based on the segmented toggle.
    pub(crate) fn effective_start_seconds(&self) -> Option<f64> {
        if self.start_from_beginning {
            None
        } else {
            self.resume_seconds.filter(|&s| s > 10.0)
        }
    }
}

/// True if the stream is immediately playable without asynchronous Cache & Play acquisition.
pub(crate) fn is_cached_or_direct(opt: &RankedStreamOption) -> bool {
    matches!(
        opt.availability.as_known(),
        Some(
            AvailabilityState::InstantCached
                | AvailabilityState::OnDemandStreamable
                | AvailabilityState::Unspecified
        )
    )
}

/// Render the centered `760px` dark frosted Stream Selector sheet with crisp sticky header.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_stream_selector_modal(
    state: &StreamSelectorState,
    show_skeleton: bool,
    modal_opacity: f32,
    refresh_btn: AnyElement,
    close_btn: AnyElement,
    resume_toggle: Option<AnyElement>,
    filter_chips: Vec<AnyElement>,
    rows: Vec<AnyElement>,
    empty_or_error: Option<AnyElement>,
) -> gpui::Stateful<Div> {
    let total_permitted = state.permitted_options().len();
    let count_label = if show_skeleton && total_permitted == 0 {
        "Finding versions…".to_owned()
    } else if total_permitted == 1 {
        "1 version".to_owned()
    } else {
        format!("{total_permitted} versions")
    };
    let mut sub_parts = Vec::new();
    if !state.subtitle.is_empty() {
        sub_parts.push(state.subtitle.clone());
    }
    if total_permitted > 0 || !state.load.is_in_flight() {
        sub_parts.push(count_label);
    }
    if state.load.is_in_flight() && total_permitted > 0 {
        sub_parts.push("Refreshing…".to_owned());
    }
    let sub_line = sub_parts.join(" · ");

    let header = div()
        .id("stream-selector-sticky-header")
        .w_full()
        .px(px(24.0))
        .py(px(18.0))
        .border_b_1()
        .border_color(THEME.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(18.0))
                        .line_height(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(state.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(18.0))
                        .font_features(tabular_nums())
                        .text_color(THEME.text_secondary)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(sub_line),
                ),
        )
        .child(
            div()
                .id("stream-selector-header-actions")
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(refresh_btn)
                .child(close_btn),
        );

    let list_body: AnyElement = if show_skeleton {
        div()
            .px(px(24.0))
            .pt(px(14.0))
            .pb(px(20.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children((0..4).map(|_| skeleton_box(712.0, 102.0)))
            .into_any_element()
    } else if let Some(msg) = empty_or_error {
        div()
            .px(px(24.0))
            .py(px(40.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .child(msg)
            .into_any_element()
    } else if rows.is_empty() && state.load.is_in_flight() {
        // Fast load (< 150ms): reserve calm modal body height without flashing skeletons.
        div().h(px(320.0)).into_any_element()
    } else {
        div()
            .id("stream-selector-list")
            .max_h(px(480.0))
            .overflow_y_scroll()
            .px(px(24.0))
            .pt(px(14.0))
            .pb(px(20.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(rows)
            .into_any_element()
    };

    let mut content = div().w_full().flex().flex_col().child(header);

    if let Some(toggle) = resume_toggle {
        content = content.child(div().px(px(24.0)).pt(px(14.0)).child(toggle));
    }

    if !filter_chips.is_empty() {
        content = content.child(
            div()
                .px(px(24.0))
                .pt(px(12.0))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .children(filter_chips),
        );
    }

    content = content.child(list_body);
    frosted_modal_shell(760.0, modal_opacity, content.into_any_element())
}

pub(crate) use super::stream_row::{
    modal_backdrop_overlay, modal_header_icon, render_stream_row, resume_label, resume_toggle_bar,
    stream_filter_chip,
};

#[cfg(test)]
mod tests {
    use super::*;
    use suyori_contracts::suyori::common::v1::DolbyVisionProfile;

    fn mk_opt(
        height: u32,
        hdr: Option<HdrProfile>,
        dv: Option<DolbyVisionProfile>,
    ) -> RankedStreamOption {
        RankedStreamOption {
            option_id: format!("opt-{height}"),
            height: Some(height),
            hdr_profile: hdr.map(Into::into),
            dolby_vision_profile: dv.map(Into::into),
            subtitle_languages: vec!["en".to_owned()],
            availability: AvailabilityState::InstantCached.into(),
            predicted_mode: DeliveryMode::DirectStream.into(),
            ..Default::default()
        }
    }

    #[test]
    fn no_dv_excludes_all_dolby_vision_and_available_filters_are_discriminating() {
        let dv_hybrid = mk_opt(
            2160,
            Some(HdrProfile::DolbyVision),
            Some(DolbyVisionProfile::DvHdr10),
        );
        let sdr_1080 = mk_opt(1080, Some(HdrProfile::Sdr), None);
        let hdr_2160 = mk_opt(2160, Some(HdrProfile::Hdr10), None);
        assert!(!StreamQuickFilter::NoDv.matches(&dv_hybrid));
        assert!(StreamQuickFilter::NoDv.matches(&sdr_1080));

        // With 2 options, filter bar stays hidden (<= 2 options).
        let small = StreamSelectorState {
            options: vec![dv_hybrid.clone(), sdr_1080.clone()],
            ..Default::default()
        };
        assert!(small.available_filters().is_empty());

        // With 3 options where all are Cached & Subbed, those redundant chips are hidden,
        // while discriminating filters (4K, 1080p, HDR, NoDv) are surfaced.
        let state = StreamSelectorState {
            options: vec![dv_hybrid, sdr_1080, hdr_2160],
            ..Default::default()
        };
        let filters = state.available_filters();
        assert!(filters.contains(&StreamQuickFilter::Uhd4k));
        assert!(filters.contains(&StreamQuickFilter::NoDv));
        assert!(!filters.contains(&StreamQuickFilter::Cached));
        assert!(!filters.contains(&StreamQuickFilter::Subbed));
    }
}
