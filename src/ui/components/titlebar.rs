//! Frameless dark client-side window titlebar with native minimize/maximize/close controls.
//!
//! Hidden automatically when the Cinema Player is in fullscreen mode.

#![forbid(unsafe_code)]

use gpui::{Div, FontWeight, MouseButton, Window, div, prelude::*, px};

use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{THEME, TITLEBAR_HEIGHT};

/// Render the slim `#09090B` client-side titlebar strip with window controls on the right.
pub(crate) fn window_titlebar(
    title: &str,
    on_close: impl Fn(&mut Window, &mut gpui::App) + 'static,
) -> Div {
    let ctrl_btn = |id: &'static str, ic: IconName, danger: bool| {
        div()
            .id(id)
            .w(px(40.0))
            .h(px(TITLEBAR_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| {
                if danger {
                    s.bg(THEME.status_error)
                } else {
                    s.bg(THEME.surface_interactive)
                }
            })
            .child(icon(ic, 14.0, THEME.text_secondary))
    };

    div()
        .w_full()
        .h(px(TITLEBAR_HEIGHT))
        .bg(THEME.canvas_base)
        .border_b_1()
        .border_color(THEME.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .flex_shrink_0()
        .child(
            div()
                .id("titlebar-drag-area")
                .flex_1()
                .h_full()
                .px(px(14.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .on_mouse_down(MouseButton::Left, |_, window: &mut Window, _| {
                    window.start_window_move();
                })
                .child(icon(IconName::Logo, 16.0, THEME.brand_accent))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(THEME.text_secondary)
                        .child(title.to_owned()),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .child(ctrl_btn("win-min", IconName::WinMinimize, false).on_click(
                    |_, window, _| {
                        window.minimize_window();
                    },
                ))
                .child(ctrl_btn("win-max", IconName::WinMaximize, false).on_click(
                    |_, window, _| {
                        window.zoom_window();
                    },
                ))
                .child(ctrl_btn("win-close", IconName::WinClose, true).on_click(
                    move |_, window, cx| {
                        on_close(window, cx);
                        window.remove_window();
                        cx.quit();
                    },
                )),
        )
}
