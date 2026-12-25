//! Floating Cinema Player popovers: Settings gear menu, Audio & Subtitles native
//! `libmpv` track picker, Watch Together room popover, and secondary hidden
//! **Stats for Nerds** diagnostics overlay (`FallbackTrace`, renderer, codecs).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, MouseButton, Stateful, div, prelude::*, px, rgba};
use suyori_contracts::suyori::api::v1::WatchTogetherRoom;

pub(crate) use super::stats_overlay::{render_stats_for_nerds, stats_close_btn};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{
    FONT_MONO, RADIUS_FULL, RADIUS_LG, RADIUS_MD, THEME, shadow_popover, tabular_nums,
};
use crate::video::{MpvTrack, MpvTrackKind};

/// Active bottom-right Cinema Player popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlayerPopover {
    Settings,
    Tracks,
    WatchTogether,
}

/// Active tab inside the Audio & Subtitles popover.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum TracksTab {
    #[default]
    Subtitles,
    Audio,
}

/// Floating glass Settings popover (`280px`) anchored bottom-right above the control bar.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_settings_popover(
    speed_buttons: Vec<AnyElement>,
    auto_next_row: AnyElement,
    auto_skip_intro_row: AnyElement,
    auto_skip_outro_row: AnyElement,
    sub_delay_row: AnyElement,
    ass_styling_row: AnyElement,
    deband_row: AnyElement,
    stats_row: AnyElement,
) -> Stateful<Div> {
    div()
        .id("player-settings-popover")
        .absolute()
        .right(px(24.0))
        .bottom(px(116.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .w(px(292.0))
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_frosted)
        .border_1()
        .border_color(THEME.border_default)
        .shadow(shadow_popover())
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child({
            let mut row1 = Vec::new();
            let mut row2 = Vec::new();
            for (idx, btn) in speed_buttons.into_iter().enumerate() {
                if idx < 3 {
                    row1.push(btn);
                } else {
                    row2.push(btn);
                }
            }
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(THEME.text_secondary)
                        .child("Playback speed"),
                )
                .child(div().w_full().flex().gap(px(6.0)).children(row1))
                .when(!row2.is_empty(), |d| {
                    d.child(div().w_full().flex().gap(px(6.0)).children(row2))
                })
        })
        .child(div().w_full().h(px(1.0)).bg(THEME.border_subtle))
        .child(auto_next_row)
        .child(auto_skip_intro_row)
        .child(auto_skip_outro_row)
        .child(sub_delay_row)
        .child(ass_styling_row)
        .child(deband_row)
        .child(div().w_full().h(px(1.0)).bg(THEME.border_subtle))
        .child(stats_row)
}

/// Compact toggle switch row inside Cinema Player popovers.
pub(crate) fn popover_toggle_row(
    id: &'static str,
    label: &str,
    checked: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .py(px(4.0))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .text_size(px(13.0))
                .text_color(THEME.text_primary)
                .child(label.to_owned()),
        )
        .child(
            div()
                .w(px(34.0))
                .h(px(18.0))
                .p(px(2.0))
                .rounded(RADIUS_FULL)
                .bg(if checked {
                    THEME.brand_accent
                } else {
                    THEME.surface_interactive_hover
                })
                .flex()
                .items_center()
                .justify_end()
                .when(!checked, |d| d.justify_start())
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded(RADIUS_FULL)
                        .bg(THEME.text_primary),
                ),
        )
}

/// Dual-tab native `libmpv` Audio & Subtitles track picker popover.
pub(crate) fn render_tracks_popover(
    tab: TracksTab,
    sub_tab_btn: AnyElement,
    audio_tab_btn: AnyElement,
    track_rows: Vec<AnyElement>,
) -> Stateful<Div> {
    let _ = tab;
    div()
        .id("player-tracks-popover")
        .absolute()
        .right(px(68.0))
        .bottom(px(116.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .w(px(300.0))
        .max_h(px(360.0))
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_frosted)
        .border_1()
        .border_color(THEME.border_default)
        .shadow(shadow_popover())
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .p(px(3.0))
                .rounded(RADIUS_FULL)
                .bg(THEME.surface_overlay)
                .flex()
                .items_center()
                .gap(px(4.0))
                .child(sub_tab_btn)
                .child(audio_tab_btn),
        )
        .child(
            div()
                .id("player-tracks-scroll")
                .max_h(px(260.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .children(track_rows),
        )
}

/// Single selectable track row inside the Audio/Subtitles popover.
pub(crate) fn track_option_row(
    id: String,
    label: String,
    meta: String,
    selected: bool,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(RADIUS_MD)
        .bg(if selected {
            THEME.surface_interactive
        } else {
            rgba(0x0000_0000)
        })
        .hover(|s| s.bg(THEME.surface_interactive))
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(if selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(THEME.text_primary)
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
                .when(!meta.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(THEME.text_tertiary)
                            .child(meta),
                    )
                }),
        )
        .when(selected, |d| {
            d.child(icon(IconName::Check, 15.0, THEME.brand_accent))
        })
}

/// Map common ISO 639-1 / ISO 639-2 language codes to plain-language display names.
pub(crate) fn language_display_name(code: &str) -> Option<&'static str> {
    match code.trim().to_ascii_lowercase().as_str() {
        "en" | "eng" => Some("English"),
        "ja" | "jpn" => Some("Japanese"),
        "es" | "spa" => Some("Spanish"),
        "fr" | "fra" | "fre" => Some("French"),
        "de" | "deu" | "ger" => Some("German"),
        "pt" | "por" => Some("Portuguese"),
        "it" | "ita" => Some("Italian"),
        "ko" | "kor" => Some("Korean"),
        "zh" | "zho" | "chi" => Some("Chinese"),
        "ru" | "rus" => Some("Russian"),
        "ar" | "ara" => Some("Arabic"),
        "tr" | "tur" => Some("Turkish"),
        _ => None,
    }
}

/// Format a human-readable track label from a `libmpv` track descriptor.
pub(crate) fn format_track_label(track: &MpvTrack) -> (String, String) {
    let lang_label = if track.lang.trim().is_empty() {
        None
    } else {
        Some(
            language_display_name(&track.lang)
                .map(str::to_owned)
                .unwrap_or_else(|| track.lang.trim().to_uppercase()),
        )
    };
    let base = if !track.title.trim().is_empty() {
        track.title.trim().to_owned()
    } else if let Some(lang) = lang_label.clone() {
        lang
    } else {
        match track.kind {
            MpvTrackKind::Audio => format!("Audio Track {}", track.id),
            MpvTrackKind::Subtitle => format!("Subtitle Track {}", track.id),
            MpvTrackKind::Video => format!("Video Track {}", track.id),
        }
    };
    let mut meta_parts = Vec::new();
    if let Some(lang) = lang_label
        && !base.eq_ignore_ascii_case(&lang)
        && !base.eq_ignore_ascii_case(track.lang.trim())
    {
        meta_parts.push(lang);
    }
    if !track.codec.is_empty() {
        meta_parts.push(track.codec.to_uppercase());
    }
    if track.external {
        meta_parts.push("External".to_owned());
    }
    (base, meta_parts.join(" · "))
}

/// Compact Watch Together popover (`Create room` / `Join room` / active room controls).
pub(crate) fn render_watch_together_popover(
    room: Option<&WatchTogetherRoom>,
    room_input: AnyElement,
    create_btn: AnyElement,
    join_btn: AnyElement,
    resync_btn: AnyElement,
    leave_btn: AnyElement,
) -> Stateful<Div> {
    let mut card = div()
        .id("player-wt-popover")
        .absolute()
        .right(px(112.0))
        .bottom(px(116.0))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .w(px(292.0))
        .p(px(14.0))
        .rounded(RADIUS_LG)
        .bg(THEME.surface_frosted)
        .border_1()
        .border_color(THEME.border_default)
        .shadow(shadow_popover())
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(THEME.text_primary)
                .child("Watch Together"),
        );

    if let Some(active) = room {
        card = card
            .child(
                div()
                    .p(px(10.0))
                    .rounded(RADIUS_MD)
                    .bg(THEME.surface_overlay)
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(THEME.text_tertiary)
                            .child("Room code"),
                    )
                    .child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(13.0))
                            .text_color(THEME.text_primary)
                            .child(active.room_id.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_features(tabular_nums())
                            .text_color(THEME.status_watching)
                            .child(format!(
                                "{} watching",
                                active.participant_profile_ids.len().max(1)
                            )),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(resync_btn)
                    .child(leave_btn),
            );
    } else {
        card = card
            .child(create_btn)
            .child(div().w_full().h(px(1.0)).bg(THEME.border_subtle))
            .child(room_input)
            .child(join_btn);
    }
    card
}
