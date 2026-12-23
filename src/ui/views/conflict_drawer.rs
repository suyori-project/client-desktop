//! Conditional amber Sync Conflict pill and slide-over `440px` Conflict Resolution Drawer.
//!
//! Shown ONLY when unresolved 3-way sync conflicts exist (`count > 0`).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, MouseButton, div, prelude::*, px};
use suyori_client_core::catalog::sync_conflict_display_name;
use suyori_contracts::suyori::api::v1::SyncConflict;

use crate::ui::format::conflict_field_label;
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{RADIUS_FULL, RADIUS_LG, RADIUS_MD, THEME, shadow_modal, tabular_nums};

/// Conditional amber conflict pill rendered ONLY when `count > 0`.
pub(crate) fn conflict_count_pill(count: usize) -> gpui::Stateful<Div> {
    let label = if count == 1 {
        "1 sync conflict".to_owned()
    } else {
        format!("{count} sync conflicts")
    };
    div()
        .id("library-conflicts-pill")
        .h(px(34.0))
        .px(px(12.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.badge_filler.bg)
        .border_1()
        .border_color(THEME.badge_filler.border)
        .text_color(THEME.badge_filler.fg)
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .font_features(tabular_nums())
        .flex()
        .items_center()
        .gap(px(6.0))
        .cursor_pointer()
        .child(icon(IconName::AlertTriangle, 14.0, THEME.badge_filler.fg))
        .child(label)
}

/// Slide-over `440px` Conflict Resolution Drawer rendered when opened.
pub(crate) fn render_conflict_drawer(
    close_btn: AnyElement,
    rows: Vec<AnyElement>,
) -> gpui::Stateful<Div> {
    div()
        .id("conflict-drawer-panel")
        .w(px(440.0))
        .h_full()
        .bg(THEME.surface_elevated)
        .border_l_1()
        .border_color(THEME.border_subtle)
        .shadow(shadow_modal())
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(
            div()
                .px(px(20.0))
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
                        .child("Sync conflicts"),
                )
                .child(close_btn),
        )
        .child(
            div()
                .id("conflict-drawer-scroll")
                .flex_1()
                .overflow_y_scroll()
                .p(px(20.0))
                .flex()
                .flex_col()
                .gap(px(14.0))
                .children(rows),
        )
}

/// Build one human-readable sync conflict item card inside the drawer.
pub(crate) fn render_conflict_row(
    conflict: &SyncConflict,
    title_name: &str,
    keep_mine_btn: AnyElement,
    use_remote_btn: AnyElement,
    merge_btn: AnyElement,
) -> Div {
    let field_label = conflict_field_label(&conflict.field_name);
    let tracker = conflict_tracker_label(conflict);

    div()
        .w_full()
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_overlay)
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child(title_name.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(THEME.text_tertiary)
                        .child(field_label.to_owned()),
                ),
        )
        .child(
            div()
                .flex()
                .gap(px(10.0))
                .child(
                    div()
                        .flex_1()
                        .p(px(10.0))
                        .rounded(RADIUS_MD)
                        .bg(THEME.surface_elevated)
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(THEME.text_tertiary)
                                .child("Your value"),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(THEME.text_primary)
                                .child(conflict.local_value.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .p(px(10.0))
                        .rounded(RADIUS_MD)
                        .bg(THEME.surface_elevated)
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(THEME.text_tertiary)
                                .child(format!("{tracker} value")),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(THEME.text_primary)
                                .child(conflict.remote_value.clone()),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(keep_mine_btn)
                .child(use_remote_btn)
                .child(merge_btn),
        )
}

fn conflict_tracker_label(conflict: &SyncConflict) -> &str {
    let name = sync_conflict_display_name(conflict);
    if name.is_empty() { "Tracker" } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_server_plugin_display_name_with_generic_fallback() {
        let with_display = SyncConflict {
            plugin_id: "custom_plugin_alpha".to_owned(),
            plugin_display_name: "Example Tracker".to_owned(),
            ..Default::default()
        };
        assert_eq!(conflict_tracker_label(&with_display), "Example Tracker");

        let with_id_only = SyncConflict {
            plugin_id: "custom_plugin_alpha".to_owned(),
            plugin_display_name: "   ".to_owned(),
            ..Default::default()
        };
        assert_eq!(conflict_tracker_label(&with_id_only), "custom_plugin_alpha");

        let empty = SyncConflict::default();
        assert_eq!(conflict_tracker_label(&empty), "Tracker");
    }
}
