//! Tabbed Profile & Preferences modal (`840px`, `Playback` | `Profiles` | `Trackers & Sync`).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::{Profile, StreamSelectionMode, TrackerProvider};

use crate::ui::components::action_pill::modal_shell;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{RADIUS_FULL, RADIUS_LG, RADIUS_MD, THEME};

/// Active tab inside the Profile & Settings modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SettingsTab {
    #[default]
    Playback,
    Profiles,
    Trackers,
}

impl SettingsTab {
    pub(crate) const ALL: [Self; 3] = [Self::Playback, Self::Profiles, Self::Trackers];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Playback => "Playback",
            Self::Profiles => "Profiles",
            Self::Trackers => "Trackers & Sync",
        }
    }
}

/// Render the `840px` tabbed Profile & Settings modal.
pub(crate) fn render_settings_modal(
    active_tab: SettingsTab,
    tab_buttons: Vec<AnyElement>,
    close_btn: AnyElement,
    body: AnyElement,
    sign_out_btn: AnyElement,
) -> gpui::Stateful<Div> {
    let _ = active_tab;
    let content = div()
        .w_full()
        .max_h(px(680.0))
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(24.0))
                .py(px(18.0))
                .border_b_1()
                .border_color(THEME.border_subtle)
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child("Settings"),
                )
                .child(close_btn),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(400.0))
                .flex()
                .child(
                    div()
                        .w(px(210.0))
                        .flex_shrink_0()
                        .p(px(16.0))
                        .border_r_1()
                        .border_color(THEME.border_subtle)
                        .flex()
                        .flex_col()
                        .justify_between()
                        .child(div().flex().flex_col().gap(px(4.0)).children(tab_buttons))
                        .child(sign_out_btn),
                )
                .child(
                    div()
                        .id("settings-body-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .p(px(24.0))
                        .child(body),
                ),
        );

    modal_shell(840.0, content.into_any_element())
}

/// Left sidebar tab item inside Settings modal.
pub(crate) fn settings_tab_row(tab: SettingsTab, active: bool) -> gpui::Stateful<Div> {
    let ic = match tab {
        SettingsTab::Playback => IconName::SlidersHorizontal,
        SettingsTab::Profiles => IconName::User,
        SettingsTab::Trackers => IconName::RefreshCw,
    };
    div()
        .id(format!("settings-tab-{}", tab.label()))
        .w_full()
        .h(px(38.0))
        .px(px(12.0))
        .rounded(RADIUS_MD)
        .bg(if active {
            THEME.surface_interactive
        } else {
            gpui::rgba(0x0000_0000)
        })
        .hover(|s| s.bg(THEME.surface_interactive))
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(10.0))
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
        .child(icon(
            ic,
            16.0,
            if active {
                THEME.brand_accent
            } else {
                THEME.text_tertiary
            },
        ))
        .child(tab.label())
}

/// Render a clean toggle switch row (`Dark Cinema` capsule, zero native checkbox chrome).
pub(crate) fn settings_toggle_row(
    id: &'static str,
    title: &str,
    description: &str,
    checked: bool,
) -> gpui::Stateful<Div> {
    let track_bg = if checked {
        THEME.brand_accent
    } else {
        THEME.surface_interactive_hover
    };
    div()
        .id(id)
        .w_full()
        .py(px(10.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(THEME.text_primary)
                        .child(title.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(THEME.text_tertiary)
                        .child(description.to_owned()),
                ),
        )
        .child(
            div()
                .w(px(40.0))
                .h(px(22.0))
                .p(px(2.0))
                .rounded(RADIUS_FULL)
                .bg(track_bg)
                .flex()
                .items_center()
                .justify_end()
                .when(!checked, |d| d.justify_start())
                .child(
                    div()
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(RADIUS_FULL)
                        .bg(THEME.text_primary),
                ),
        )
}

/// Segmented control for `StreamSelectionMode` (`Play best match` | `Always choose`).
pub(crate) fn stream_mode_segmented(
    current: StreamSelectionMode,
    auto_btn: AnyElement,
    choose_btn: AnyElement,
) -> Div {
    let _ = current;
    div()
        .w_full()
        .py(px(8.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(THEME.text_primary)
                .child("Stream selection"),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(THEME.text_tertiary)
                .child("Choose whether clicking Play starts the top-ranked stream automatically or asks you to pick a version."),
        )
        .child(
            div()
                .p(px(4.0))
                .rounded(RADIUS_FULL)
                .bg(THEME.surface_overlay)
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(auto_btn)
                .child(choose_btn),
        )
}

/// Build one segment pill inside a segmented control.
pub(crate) fn segment_pill(id: &'static str, label: &str, active: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_1()
        .h(px(34.0))
        .rounded(RADIUS_FULL)
        .bg(if active {
            THEME.action_primary_bg
        } else {
            gpui::rgba(0x0000_0000)
        })
        .text_color(if active {
            THEME.action_primary_fg
        } else {
            THEME.text_secondary
        })
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(label.to_owned())
}

/// Render a profile row in the Profiles tab.
pub(crate) fn profile_row(profile: &Profile, is_active: bool, actions: Vec<AnyElement>) -> Div {
    let subtitle = if profile.is_default {
        "Default profile"
    } else if is_active {
        "Active"
    } else {
        "Profile"
    };
    div()
        .w_full()
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_overlay)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .w(px(36.0))
                        .h(px(36.0))
                        .rounded(RADIUS_FULL)
                        .bg(if is_active {
                            THEME.brand_accent_muted
                        } else {
                            THEME.surface_interactive
                        })
                        .text_color(if is_active {
                            THEME.brand_accent
                        } else {
                            THEME.text_primary
                        })
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            profile
                                .name
                                .chars()
                                .next()
                                .map(|c| c.to_uppercase().to_string())
                                .unwrap_or_else(|| "P".to_owned()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(THEME.text_primary)
                                .child(profile.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(THEME.text_tertiary)
                                .child(subtitle),
                        ),
                ),
        )
        .child(div().flex().items_center().gap(px(8.0)).children(actions))
}

/// Render a tracker link row in the Trackers & Sync tab.
pub(crate) fn tracker_row(
    provider: &TrackerProvider,
    linked_handle: Option<&str>,
    action_btn: AnyElement,
) -> Div {
    let status = match linked_handle {
        Some(handle) if !handle.is_empty() => format!("Connected as {handle}"),
        Some(_) => "Connected".to_owned(),
        None => "Not connected".to_owned(),
    };
    div()
        .w_full()
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_overlay)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child(if provider.display_name.trim().is_empty() {
                            provider.plugin_id.clone()
                        } else {
                            provider.display_name.clone()
                        }),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(if linked_handle.is_some() {
                            THEME.status_watching
                        } else {
                            THEME.text_tertiary
                        })
                        .child(status),
                ),
        )
        .child(action_btn)
}
