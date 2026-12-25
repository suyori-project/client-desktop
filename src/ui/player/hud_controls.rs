//! Auto-hiding Cinema Player HUD overlay bars, Skip Intro/Outro pill, Up Next card,
//! and failover/buffering overlays.

#![forbid(unsafe_code)]

use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, MouseButton, Render, Window, div,
    prelude::*, px, rgba,
};

use crate::ui::components::action_pill::artwork_image;
use crate::ui::format::{format_duration, format_ends_at, format_local_clock, format_timestamp};
use crate::ui::icons::{IconName, icon};
use crate::ui::image_cache::ImageCache;
use crate::ui::theme::{
    RADIUS_FULL, RADIUS_LG, RADIUS_MD, RADIUS_SM, THEME, scrim_player_bottom, scrim_player_top,
    shadow_popover, tabular_nums,
};

/// Top Cinema Player overlay bar (Back + Series/Episode title + Watch Together pill + Clock).
pub(crate) fn render_player_top_bar(
    series_title: &str,
    episode_subtitle: &str,
    back_btn: AnyElement,
    watch_together_pill: Option<AnyElement>,
) -> Div {
    let mut right = div().flex().items_center().gap(px(12.0));
    if let Some(wt) = watch_together_pill {
        right = right.child(wt);
    }
    right = right.child(
        div()
            .text_size(px(13.0))
            .font_features(tabular_nums())
            .text_color(THEME.text_secondary)
            .child(format_local_clock()),
    );

    div()
        .absolute()
        .top(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .h(px(124.0))
        .bg(scrim_player_top())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .px(px(24.0))
        .pt(px(20.0))
        .flex()
        .items_start()
        .justify_between()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(back_btn)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(THEME.text_secondary)
                                .child(series_title.to_owned()),
                        )
                        .when(!episode_subtitle.is_empty(), |d| {
                            d.child(
                                div()
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(THEME.text_primary)
                                    .child(episode_subtitle.to_owned()),
                            )
                        }),
                ),
        )
        .child(right)
}

/// Compute remaining wall-clock seconds adjusted for current playback speed.
pub(crate) fn remaining_wall_seconds(position: f64, duration: f64, playback_speed: f64) -> f64 {
    if !duration.is_finite() || duration <= 0.0 {
        return 0.0;
    }
    let pos = if position.is_finite() && position > 0.0 {
        position
    } else {
        0.0
    };
    let speed = if playback_speed.is_finite() {
        playback_speed.max(0.25)
    } else {
        1.0
    };
    (duration - pos).max(0.0) / speed
}

/// Bottom Cinema Player transport bar with scrub timeline, transport controls,
/// tabular time + speed-adjusted `Ends at`, and clean right-hand tool icons.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_player_bottom_bar(
    timeline: AnyElement,
    play_pause_btn: AnyElement,
    back10_btn: AnyElement,
    fwd10_btn: AnyElement,
    next_ep_btn: Option<AnyElement>,
    volume_control: AnyElement,
    position: f64,
    duration: f64,
    playback_speed: f64,
    versions_btn: AnyElement,
    tracks_btn: AnyElement,
    watch_together_btn: AnyElement,
    settings_btn: AnyElement,
    fullscreen_btn: AnyElement,
) -> Div {
    let has_duration = duration.is_finite() && duration > 0.0;
    let remaining = remaining_wall_seconds(position, duration, playback_speed);
    let mut left_cluster = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .child(play_pause_btn)
        .child(back10_btn)
        .child(fwd10_btn);
    if let Some(next_btn) = next_ep_btn {
        left_cluster = left_cluster.child(next_btn);
    }
    left_cluster = left_cluster.child(volume_control).child(
        div()
            .pl(px(6.0))
            .flex()
            .items_center()
            .gap(px(4.0))
            .font_features(tabular_nums())
            .text_size(px(13.0))
            .child(
                div()
                    .text_color(THEME.text_primary)
                    .font_weight(FontWeight::MEDIUM)
                    .child(format_timestamp(position)),
            )
            .child(
                div()
                    .text_color(THEME.text_secondary)
                    .child(format!("/ {}", format_duration(duration))),
            ),
    );

    let mut right_cluster = div().flex().items_center().gap(px(6.0));
    if has_duration {
        right_cluster = right_cluster.child(
            div()
                .pr(px(8.0))
                .text_size(px(12.0))
                .font_features(tabular_nums())
                .text_color(THEME.text_tertiary)
                .child(format_ends_at(remaining)),
        );
    }
    right_cluster = right_cluster
        .child(versions_btn)
        .child(tracks_btn)
        .child(watch_together_btn)
        .child(settings_btn)
        .child(fullscreen_btn);

    div()
        .absolute()
        .bottom(px(0.0))
        .left(px(0.0))
        .right(px(0.0))
        .h(px(148.0))
        .bg(scrim_player_bottom())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .px(px(24.0))
        .pb(px(18.0))
        .flex()
        .flex_col()
        .justify_end()
        .gap(px(8.0))
        .child(timeline)
        .child(
            div()
                .h(px(44.0))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(left_cluster)
                .child(right_cluster),
        )
}

/// Floating contextual `Skip Intro` / `Skip Outro` frosted glass pill with `S` keycap.
pub(crate) fn render_skip_segment_pill(label: &str, hud_visible: bool) -> gpui::Stateful<Div> {
    let bottom = if hud_visible { 116.0 } else { 32.0 };
    div()
        .id("player-skip-segment")
        .absolute()
        .right(px(24.0))
        .bottom(px(bottom))
        .h(px(40.0))
        .px(px(18.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.surface_frosted)
        .border_1()
        .border_color(THEME.border_strong)
        .hover(|s| s.bg(THEME.surface_interactive_hover))
        .shadow(shadow_popover())
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(THEME.text_primary)
                .child(label.to_owned()),
        )
        .child(
            div()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(RADIUS_SM)
                .bg(THEME.surface_interactive)
                .border_1()
                .border_color(THEME.border_subtle)
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(THEME.text_secondary)
                .child("S"),
        )
}

/// Floating `Up Next` card (`300px`) shown near the end of an episode when a next episode exists.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_up_next_card(
    ep_label: &str,
    ep_title: &str,
    still_url: Option<&str>,
    cache: &ImageCache,
    hud_visible: bool,
    play_now_btn: AnyElement,
    dismiss_btn: AnyElement,
) -> Div {
    let bottom = if hud_visible { 116.0 } else { 32.0 };
    div()
        .absolute()
        .right(px(24.0))
        .bottom(px(bottom))
        .w(px(300.0))
        .p(px(12.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_frosted)
        .border_1()
        .border_color(THEME.border_default)
        .shadow(shadow_popover())
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(88.0))
                        .h(px(50.0))
                        .rounded(RADIUS_MD)
                        .overflow_hidden()
                        .flex_shrink_0()
                        .child(artwork_image(cache, still_url, None)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .font_features(tabular_nums())
                                .text_color(THEME.brand_accent)
                                .child(format!("Up Next · {ep_label}")),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(THEME.text_primary)
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(ep_title.to_owned()),
                        ),
                )
                .child(dismiss_btn),
        )
        .child(play_now_btn)
}

struct HudTooltip {
    text: &'static str,
}

impl Render for HudTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(RADIUS_SM)
            .bg(THEME.surface_frosted)
            .border_1()
            .border_color(THEME.border_default)
            .shadow(shadow_popover())
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(THEME.text_primary)
            .whitespace_nowrap()
            .child(self.text)
    }
}

/// Compact `36×36px` outlined HUD icon control button with Dark Cinema hover tooltip.
pub(crate) fn hud_icon_btn(
    id: &'static str,
    ic: IconName,
    icon_size: f32,
    active: bool,
    tooltip_text: &'static str,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .w(px(36.0))
        .h(px(36.0))
        .rounded(RADIUS_FULL)
        .bg(if active {
            THEME.action_secondary_bg_hover
        } else {
            rgba(0x0000_0000)
        })
        .hover(|s| s.bg(THEME.action_secondary_bg))
        .cursor_pointer()
        .tooltip(move |_window, cx| cx.new(|_| HudTooltip { text: tooltip_text }).into())
        .flex()
        .items_center()
        .justify_center()
        .child(icon(
            ic,
            icon_size,
            if active {
                THEME.brand_accent
            } else {
                THEME.text_primary
            },
        ))
}

/// Active Watch Together badge shown in the top-right player bar only when joined/hosting.
pub(crate) fn watch_together_status_pill(participants: usize) -> gpui::Stateful<Div> {
    div()
        .id("player-wt-active-pill")
        .h(px(32.0))
        .px(px(12.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.surface_frosted)
        .border_1()
        .border_color(THEME.border_default)
        .cursor_pointer()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(7.0))
                .h(px(7.0))
                .rounded(RADIUS_FULL)
                .bg(THEME.status_watching),
        )
        .child(icon(IconName::Users, 14.0, THEME.text_primary))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .font_features(tabular_nums())
                .text_color(THEME.text_primary)
                .child(format!("{participants} watching")),
        )
}
