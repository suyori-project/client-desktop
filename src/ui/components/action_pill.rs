//! Canonical pill buttons, semantic release badges, filter chips, artwork fallbacks,
//! loading skeletons, toasts, and translucent modal shells.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{
    AnyElement, Div, FontWeight, MouseButton, ObjectFit, SharedString, Stateful, div, img,
    prelude::*, px, rgba,
};
use suyori_contracts::suyori::common::v1::MediaDomain;

use crate::ui::format::domain_icon;
use crate::ui::icons::{IconName, icon};
use crate::ui::image_cache::{CachedImage, ImageCache};
use crate::ui::stability::{ARTWORK_FADE_DURATION, prefers_reduced_motion, transition_opacity};
use crate::ui::theme::{
    BadgePalette, RADIUS_FULL, RADIUS_LG, RADIUS_MD, RADIUS_XL, THEME, shadow_modal,
    shadow_popover, tabular_nums,
};

/// Dominant high-contrast primary action pill (`#F4F4F6` bg / `#09090B` fg, `height: 44px`).
pub(crate) fn primary_pill(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    leading_icon: Option<IconName>,
) -> Stateful<Div> {
    let mut btn = div()
        .id(id.into())
        .h(px(44.0))
        .px(px(24.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.action_primary_bg)
        .hover(|s| s.bg(THEME.action_primary_bg_hover))
        .text_color(THEME.action_primary_fg)
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .cursor_pointer();
    if let Some(ic) = leading_icon {
        btn = btn.child(icon(ic, 18.0, THEME.action_primary_fg));
    }
    btn.child(label.into())
}

/// Primary split-pill container (`AUTO_PLAY` mode: 1-click Play + compact version chevron).
pub(crate) fn primary_split_pill(main_btn: AnyElement, chevron_btn: AnyElement) -> Div {
    div()
        .h(px(44.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.action_primary_bg)
        .overflow_hidden()
        .flex()
        .items_center()
        .child(main_btn)
        .child(div().w(px(1.0)).h(px(22.0)).bg(rgba(0x0909_0B29)))
        .child(chevron_btn)
}

/// Left primary action segment inside [`primary_split_pill`].
pub(crate) fn primary_split_main(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    leading_icon: Option<IconName>,
) -> Stateful<Div> {
    let mut btn = div()
        .id(id.into())
        .h_full()
        .pl(px(22.0))
        .pr(px(16.0))
        .hover(|s| s.bg(THEME.action_primary_bg_hover))
        .text_color(THEME.action_primary_fg)
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .cursor_pointer();
    if let Some(ic) = leading_icon {
        btn = btn.child(icon(ic, 18.0, THEME.action_primary_fg));
    }
    btn.child(label.into())
}

/// Compact right split-chevron button (`38px`) inside [`primary_split_pill`].
pub(crate) fn primary_split_chevron(id: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id.into())
        .w(px(38.0))
        .h_full()
        .hover(|s| s.bg(THEME.action_primary_bg_hover))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon(IconName::ChevronDown, 16.0, THEME.action_primary_fg))
}

/// Subtle translucent secondary pill (`#FFFFFF1A` bg / `#F4F4F6` fg, `height: 44px`).
pub(crate) fn secondary_pill(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    leading_icon: Option<IconName>,
) -> Stateful<Div> {
    let mut btn = div()
        .id(id.into())
        .h(px(44.0))
        .px(px(20.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.action_secondary_bg)
        .hover(|s| s.bg(THEME.action_secondary_bg_hover))
        .text_color(THEME.action_secondary_fg)
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.0))
        .cursor_pointer();
    if let Some(ic) = leading_icon {
        btn = btn.child(icon(ic, 18.0, THEME.action_secondary_fg));
    }
    btn.child(label.into())
}

/// Compact `36×36px` circular/rounded icon button.
pub(crate) fn icon_button(
    id: impl Into<SharedString>,
    ic: IconName,
    size_px: f32,
    active: bool,
) -> Stateful<Div> {
    let bg = if active {
        THEME.surface_interactive_hover
    } else {
        THEME.action_secondary_bg
    };
    let fg = if active {
        THEME.brand_accent
    } else {
        THEME.text_primary
    };
    div()
        .id(id.into())
        .w(px(size_px))
        .h(px(size_px))
        .rounded(RADIUS_FULL)
        .bg(bg)
        .hover(|s| s.bg(THEME.action_secondary_bg_hover))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(icon(ic, 18.0, fg))
}

/// Semantic translucent release or metadata badge pill (`>= 4.5:1` contrast).
pub(crate) fn badge_pill(
    label: impl Into<SharedString>,
    palette: BadgePalette,
    leading_icon: Option<IconName>,
) -> Div {
    let mut el = div()
        .h(px(22.0))
        .px(px(8.0))
        .rounded(RADIUS_FULL)
        .bg(palette.bg)
        .border_1()
        .border_color(palette.border)
        .text_color(palette.fg)
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .font_features(tabular_nums())
        .flex()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0();
    if let Some(ic) = leading_icon {
        el = el.child(icon(ic, 12.0, palette.fg));
    }
    el.child(label.into())
}

/// Compact selectable filter chip (`height: 30px`, `radiiPx.full`).
pub(crate) fn filter_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let (bg, fg, border) = if active {
        (
            THEME.action_primary_bg,
            THEME.action_primary_fg,
            THEME.action_primary_bg,
        )
    } else {
        (
            THEME.surface_interactive,
            THEME.text_secondary,
            THEME.border_subtle,
        )
    };
    div()
        .id(id.into())
        .h(px(30.0))
        .px(px(12.0))
        .rounded(RADIUS_FULL)
        .bg(bg)
        .border_1()
        .border_color(border)
        .hover(|s| {
            if active {
                s.bg(THEME.action_primary_bg_hover)
            } else {
                s.bg(THEME.surface_interactive_hover)
                    .text_color(THEME.text_primary)
            }
        })
        .text_color(fg)
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .flex()
        .items_center()
        .gap(px(6.0))
        .cursor_pointer()
        .flex_shrink_0()
        .child(label.into())
}

/// Shared neutral artwork fallback surface with a crisp `24px` domain vector glyph.
/// Never renders letter avatars, colored text boxes, or broken image icons.
pub(crate) fn artwork_fallback(domain: Option<MediaDomain>) -> Div {
    div()
        .size_full()
        .bg(THEME.artwork_fallback)
        .flex()
        .items_center()
        .justify_center()
        .child(icon(domain_icon(domain), 26.0, THEME.text_tertiary))
}

/// Render a cached borderless image with cover fit, smooth `180ms` fade-in (respecting
/// reduced-motion), reserved fallback box while loading, and shared neutral fallback.
pub(crate) fn artwork_image(
    cache: &ImageCache,
    url: Option<&str>,
    domain: Option<MediaDomain>,
) -> AnyElement {
    let Some(url) = url.filter(|u| !u.trim().is_empty()) else {
        return artwork_fallback(domain).into_any_element();
    };
    let (state, fade_start) = cache.get_or_load_with_fade(url);
    match state {
        CachedImage::Ready(render_img) => {
            let (alpha, _) = transition_opacity(
                fade_start,
                ARTWORK_FADE_DURATION,
                Instant::now(),
                prefers_reduced_motion(),
            );
            let el = img(render_img).size_full().object_fit(ObjectFit::Cover);
            if alpha < 0.999 {
                div()
                    .size_full()
                    .bg(THEME.artwork_fallback)
                    .child(el.opacity(alpha))
                    .into_any_element()
            } else {
                el.into_any_element()
            }
        }
        CachedImage::Loading => div()
            .size_full()
            .bg(THEME.artwork_fallback)
            .into_any_element(),
        CachedImage::Failed => artwork_fallback(domain).into_any_element(),
    }
}

/// Shimmer-style loading placeholder matching exact card geometry.
pub(crate) fn skeleton_box(width: f32, height: f32) -> Div {
    div()
        .w(px(width))
        .h(px(height))
        .rounded(RADIUS_MD)
        .bg(THEME.surface_elevated)
        .flex_shrink_0()
}

/// Transient non-blocking top-center toast notification (`3000ms` default).
pub(crate) fn toast_banner(message: &str, is_error: bool) -> Div {
    let accent = if is_error {
        THEME.status_error
    } else {
        THEME.status_success
    };
    let ic = if is_error {
        IconName::AlertTriangle
    } else {
        IconName::Check
    };
    div()
        .px(px(16.0))
        .py(px(10.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.surface_overlay)
        .border_1()
        .border_color(THEME.border_default)
        .shadow(shadow_popover())
        .flex()
        .items_center()
        .gap(px(8.0))
        .text_color(THEME.text_primary)
        .text_size(px(13.0))
        .font_weight(FontWeight::MEDIUM)
        .child(icon(ic, 15.0, accent))
        .child(message.to_owned())
}

/// Centered translucent floating modal shell (`surface_elevated`).
pub(crate) fn modal_shell(width_px: f32, content: AnyElement) -> Stateful<Div> {
    div()
        .id("modal-shell-card")
        .w(px(width_px))
        .max_w(px(width_px))
        .rounded(RADIUS_XL)
        .bg(THEME.surface_elevated)
        .border_1()
        .border_color(THEME.border_subtle)
        .shadow(shadow_modal())
        .overflow_hidden()
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(content)
}

/// Dark frosted floating sheet shell (single translucent layer, zero opaque backing seam).
pub(crate) fn frosted_modal_shell(
    width_px: f32,
    opacity: f32,
    content: AnyElement,
) -> Stateful<Div> {
    div()
        .id("frosted-modal-shell")
        .w(px(width_px))
        .max_w(px(width_px))
        .rounded(RADIUS_XL)
        .bg(THEME.surface_frosted_modal)
        .border_1()
        .border_color(THEME.border_default)
        .shadow(shadow_modal())
        .overflow_hidden()
        .opacity(opacity.clamp(0.0, 1.0))
        .flex()
        .flex_col()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(|_, _, cx| cx.stop_propagation())
        .child(content)
}

/// Compact inline error banner with a working Retry button (never masquerades as empty state).
pub(crate) fn error_banner(message: &str, retry_id: &'static str, on_retry: AnyElement) -> Div {
    let _ = retry_id;
    div()
        .w_full()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_elevated)
        .border_1()
        .border_color(THEME.border_subtle)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .text_color(THEME.text_primary)
                .text_size(px(14.0))
                .child(icon(IconName::AlertTriangle, 18.0, THEME.status_error))
                .child(message.to_owned()),
        )
        .child(on_retry)
}
