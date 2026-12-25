//! End-of-file completion overlays for the Cinema Player:
//! auto-next countdown card and Replay prompt.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, MouseButton, Stateful, div, prelude::*, px, rgba};

use crate::ui::components::action_pill::artwork_image;
use crate::ui::icons::{IconName, icon};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{
    RADIUS_FULL, RADIUS_LG, RADIUS_MD, RADIUS_XL, THEME, shadow_modal, tabular_nums,
};

/// Centered frosted `Up Next` countdown overlay shown at EOF when `auto_next` is active.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_auto_next_countdown_overlay(
    ep_label: &str,
    ep_title: &str,
    still_url: Option<&str>,
    remaining_secs: u8,
    cache: &ImageCache,
    play_now_btn: AnyElement,
    cancel_btn: AnyElement,
    replay_btn: AnyElement,
) -> Stateful<Div> {
    div()
        .id("player-eof-autonext")
        .absolute()
        .inset_0()
        .bg(rgba(0x0909_0BD0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(500.0))
                .p(px(24.0))
                .rounded(RADIUS_XL)
                .bg(THEME.surface_frosted)
                .border_1()
                .border_color(THEME.border_default)
                .shadow(shadow_modal())
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_features(tabular_nums())
                        .text_color(THEME.brand_accent)
                        .child(format!("Up Next in {remaining_secs}s")),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(14.0))
                        .child(
                            div()
                                .w(px(136.0))
                                .h(px(76.0))
                                .rounded(RADIUS_MD)
                                .overflow_hidden()
                                .flex_shrink_0()
                                .bg(THEME.artwork_fallback)
                                .child(artwork_image(cache, still_url, None)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .font_features(tabular_nums())
                                        .text_color(THEME.text_secondary)
                                        .child(ep_label.to_owned()),
                                )
                                .child(
                                    div()
                                        .text_size(px(16.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(THEME.text_primary)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(ep_title.to_owned()),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.0))
                        .child(play_now_btn)
                        .child(cancel_btn)
                        .child(replay_btn),
                ),
        )
}

/// Centered frosted Replay prompt shown at EOF when auto-next is disabled or no next episode exists.
pub(crate) fn render_replay_prompt_overlay(
    series_title: &str,
    episode_subtitle: &str,
    replay_btn: AnyElement,
    next_ep_btn: Option<AnyElement>,
    back_btn: AnyElement,
) -> Stateful<Div> {
    let mut actions = div()
        .pt(px(4.0))
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .child(replay_btn);
    if let Some(next_btn) = next_ep_btn {
        actions = actions.child(next_btn);
    }
    actions = actions.child(back_btn);

    div()
        .id("player-eof-replay")
        .absolute()
        .inset_0()
        .bg(rgba(0x0909_0BD0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(520.0))
                .p(px(28.0))
                .rounded(RADIUS_LG)
                .bg(THEME.surface_frosted)
                .border_1()
                .border_color(THEME.border_default)
                .shadow(shadow_modal())
                .flex()
                .flex_col()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child(series_title.to_owned()),
                )
                .when(!episode_subtitle.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(13.0))
                            .text_color(THEME.text_secondary)
                            .child(episode_subtitle.to_owned()),
                    )
                })
                .child(actions),
        )
}

/// Centered recovery overlay shown ONLY when all automatic failover options are exhausted.
pub(crate) fn render_recovery_overlay(
    message: &str,
    choose_version_btn: AnyElement,
    retry_btn: AnyElement,
    back_btn: AnyElement,
) -> Div {
    div()
        .absolute()
        .inset_0()
        .bg(rgba(0x0909_0BD8))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(540.0))
                .p(px(28.0))
                .rounded(RADIUS_XL)
                .bg(THEME.surface_elevated)
                .border_1()
                .border_color(THEME.border_subtle)
                .shadow(shadow_modal())
                .flex()
                .flex_col()
                .items_center()
                .gap(px(14.0))
                .child(icon(IconName::AlertTriangle, 32.0, THEME.status_error))
                .child(
                    div()
                        .text_size(px(18.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child("Playback couldn't continue."),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(THEME.text_secondary)
                        .child(message.to_owned()),
                )
                .child(
                    div()
                        .pt(px(8.0))
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .child(choose_version_btn)
                        .child(retry_btn)
                        .child(back_btn),
                ),
        )
}

/// Non-blocking centered buffering indicator pill positioned strictly clear of top/bottom HUD bars.
pub(crate) fn render_buffering_pill() -> Stateful<Div> {
    div()
        .id("player-buffering-band")
        .absolute()
        .top(px(140.0))
        .bottom(px(160.0))
        .left_0()
        .right_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("player-buffering-pill")
                .px(px(18.0))
                .py(px(10.0))
                .rounded(RADIUS_FULL)
                .bg(THEME.surface_frosted)
                .border_1()
                .border_color(THEME.border_default)
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(THEME.text_primary)
                .child("Buffering…"),
        )
}
