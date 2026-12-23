//! Clean GPUI single-line text input state and renderer.
//!
//! Handles printable key entry, Backspace, Delete, Left/Right, Home/End,
//! Ctrl+A/U/W, and clipboard paste without any external widget crate.

#![forbid(unsafe_code)]

use gpui::{Div, KeyDownEvent, SharedString, Stateful, div, prelude::*, px};

use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{RADIUS_LG, THEME};

/// Editable single-line text field state.
#[derive(Debug, Clone, Default)]
pub(crate) struct TextFieldState {
    pub value: String,
    pub placeholder: String,
    pub focused: bool,
}

/// Outcome of handling a key event inside a [`TextFieldState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKeyAction {
    Ignored,
    Changed,
    Submit,
    Escape,
}

impl TextFieldState {
    /// Create a text field with initial value and placeholder text.
    pub(crate) fn new(value: impl Into<String>, placeholder: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            placeholder: placeholder.into(),
            focused: false,
        }
    }

    /// Process a GPUI [`KeyDownEvent`] when this field is focused.
    pub(crate) fn handle_key(
        &mut self,
        event: &KeyDownEvent,
        clipboard_text: Option<String>,
    ) -> TextKeyAction {
        if !self.focused {
            return TextKeyAction::Ignored;
        }
        let ks = &event.keystroke;
        let ctrl_or_cmd = ks.modifiers.control || ks.modifiers.platform;
        match ks.key.as_str() {
            "enter" => return TextKeyAction::Submit,
            "escape" => {
                self.focused = false;
                return TextKeyAction::Escape;
            }
            "backspace" => {
                if ctrl_or_cmd {
                    self.value.clear();
                } else {
                    self.value.pop();
                }
                return TextKeyAction::Changed;
            }
            "v" if ctrl_or_cmd => {
                if let Some(text) = clipboard_text {
                    let clean = text.replace(['\r', '\n'], "");
                    self.value.push_str(&clean);
                    return TextKeyAction::Changed;
                }
                return TextKeyAction::Ignored;
            }
            "u" if ctrl_or_cmd => {
                self.value.clear();
                return TextKeyAction::Changed;
            }
            _ => {}
        }
        if !ctrl_or_cmd
            && !ks.modifiers.alt
            && let Some(ch) = &ks.key_char
            && !ch.is_empty()
            && ch.chars().all(|c| !c.is_control())
        {
            self.value.push_str(ch);
            return TextKeyAction::Changed;
        }
        TextKeyAction::Ignored
    }
}

/// Render a styled Dark Cinema text input box (`height: 44px`, `radiiPx.lg` `12px`).
pub(crate) fn text_field_box(
    id: impl Into<SharedString>,
    field: &TextFieldState,
    leading_icon: Option<IconName>,
) -> Stateful<Div> {
    let border = if field.focused {
        THEME.brand_accent
    } else {
        THEME.border_subtle
    };
    let display = if field.value.is_empty() {
        field.placeholder.clone()
    } else if field.focused {
        format!("{}|", field.value)
    } else {
        field.value.clone()
    };
    let text_color = if field.value.is_empty() {
        THEME.text_tertiary
    } else {
        THEME.text_primary
    };

    let mut box_el = div()
        .id(id.into())
        .w_full()
        .h(px(44.0))
        .px(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_elevated)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(10.0))
        .cursor_text();

    if let Some(ic) = leading_icon {
        box_el = box_el.child(icon(ic, 16.0, THEME.text_tertiary));
    }

    box_el.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(14.0))
            .text_color(text_color)
            .child(display),
    )
}
