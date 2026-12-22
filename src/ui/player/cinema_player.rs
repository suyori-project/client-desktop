//! Immersive Cinema Player state, auto-hide controller (`2.8s`), keyboard shortcuts,
//! and recovery overlay composited over zero-copy `libmpv` `gpu_canvas`.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use gpui::{AnyElement, Div, FontWeight, KeyDownEvent, div, prelude::*, px, rgba};
use suyori_contracts::suyori::api::v1::WatchTogetherRoom;

use super::popovers::{PlayerPopover, TracksTab};
use crate::app::{ActivePlaybackSession, SkipSegmentTrigger};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{PLAYER_HUD_AUTO_HIDE_MS, RADIUS_FULL, RADIUS_XL, THEME, shadow_modal};

/// Metadata about the next sequential episode for the floating `Up Next` card.
#[derive(Debug, Clone)]
pub(crate) struct NextEpisodeInfo {
    pub canonical_media_id: String,
    pub canonical_episode_id: String,
    pub code_label: String,
    pub title: String,
    pub still_url: Option<String>,
}

/// Live Cinema Player HUD & interaction state.
pub(crate) struct CinemaPlayerState {
    pub session: Option<ActivePlaybackSession>,
    pub series_title: String,
    pub episode_subtitle: String,
    pub next_episode: Option<NextEpisodeInfo>,
    pub up_next_dismissed: bool,
    pub hud_visible: bool,
    pub last_activity: Instant,
    pub hover_timeline_seconds: Option<f64>,
    pub open_popover: Option<PlayerPopover>,
    pub tracks_tab: TracksTab,
    pub stats_open: bool,
    pub auto_next: bool,
    pub auto_skip_intro: bool,
    pub auto_skip_outro: bool,
    pub active_room: Option<WatchTogetherRoom>,
    pub recovery_error: Option<String>,
    pub last_reported_at: Instant,
    pub last_auto_skipped_end: Option<f64>,
}

impl Default for CinemaPlayerState {
    fn default() -> Self {
        let now = Instant::now();
        Self {
            session: None,
            series_title: String::new(),
            episode_subtitle: String::new(),
            next_episode: None,
            up_next_dismissed: false,
            hud_visible: true,
            last_activity: now,
            hover_timeline_seconds: None,
            open_popover: None,
            tracks_tab: TracksTab::Subtitles,
            stats_open: false,
            auto_next: true,
            auto_skip_intro: false,
            auto_skip_outro: false,
            active_room: None,
            recovery_error: None,
            last_reported_at: now,
            last_auto_skipped_end: None,
        }
    }
}

impl CinemaPlayerState {
    /// Record user interaction and reveal HUD immediately.
    pub(crate) fn wake_hud(&mut self) {
        self.hud_visible = true;
        self.last_activity = Instant::now();
    }

    /// Evaluate the `2.8s` auto-hide timer while playing and no popover/modal is open.
    pub(crate) fn update_auto_hide(&mut self, paused: bool, external_modal_open: bool) -> bool {
        let hold_open = paused
            || external_modal_open
            || self.open_popover.is_some()
            || self.hover_timeline_seconds.is_some()
            || self.recovery_error.is_some();
        if hold_open {
            let changed = !self.hud_visible;
            self.hud_visible = true;
            return changed;
        }
        if self.hud_visible
            && self.last_activity.elapsed() >= Duration::from_millis(PLAYER_HUD_AUTO_HIDE_MS)
        {
            self.hud_visible = false;
            return true;
        }
        false
    }

    /// Return the currently active skip segment (`Skip Intro` / `Skip Outro`), if any.
    pub(crate) fn active_skip(&self, position_seconds: f64) -> Option<SkipSegmentTrigger> {
        self.session
            .as_ref()
            .and_then(|s| s.active_skip_segment(position_seconds))
    }

    /// True when the `Up Next` card should appear (final 30s or active Outro, not dismissed).
    pub(crate) fn should_show_up_next(&self, position: f64, duration: f64) -> bool {
        if self.up_next_dismissed || self.next_episode.is_none() || duration <= 30.0 {
            return false;
        }
        let near_end = (duration - position) <= 30.0;
        let in_outro = self
            .active_skip(position)
            .is_some_and(|s| s.label.contains("Outro") || s.label.contains("Credits"));
        near_end || in_outro
    }
}

/// Logical player command decoded from a keyboard shortcut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlayerHotkey {
    TogglePause,
    SeekDelta(i32),
    VolumeDelta(i32),
    ToggleMute,
    ToggleFullscreen,
    ToggleSubtitles,
    SkipSegment,
    ToggleVersions,
    ToggleStats,
    EscapeLayer,
}

/// Map a GPUI `KeyDownEvent` to a [`PlayerHotkey`] when no text input is focused.
/// Ignores browser/OS modifier chords (`Ctrl/Cmd+C`, `Ctrl/Cmd+F`, etc.).
pub(crate) fn map_player_hotkey(event: &KeyDownEvent) -> Option<PlayerHotkey> {
    let ks = &event.keystroke;
    let ctrl_or_cmd = ks.modifiers.control || ks.modifiers.platform;
    if ks.key == "d" && ctrl_or_cmd && ks.modifiers.shift {
        return Some(PlayerHotkey::ToggleStats);
    }
    if ctrl_or_cmd || ks.modifiers.alt {
        return None;
    }
    match ks.key.as_str() {
        "space" | "k" => Some(PlayerHotkey::TogglePause),
        "left" | "j" => Some(PlayerHotkey::SeekDelta(if ks.modifiers.shift {
            -30
        } else {
            -10
        })),
        "right" | "l" => Some(PlayerHotkey::SeekDelta(if ks.modifiers.shift {
            30
        } else {
            10
        })),
        "up" => Some(PlayerHotkey::VolumeDelta(5)),
        "down" => Some(PlayerHotkey::VolumeDelta(-5)),
        "m" => Some(PlayerHotkey::ToggleMute),
        "f" => Some(PlayerHotkey::ToggleFullscreen),
        "c" => Some(PlayerHotkey::ToggleSubtitles),
        "s" => Some(PlayerHotkey::SkipSegment),
        "v" => Some(PlayerHotkey::ToggleVersions),
        "i" => Some(PlayerHotkey::ToggleStats),
        "escape" => Some(PlayerHotkey::EscapeLayer),
        _ => None,
    }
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
                .w(px(420.0))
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
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(choose_version_btn)
                        .child(retry_btn)
                        .child(back_btn),
                ),
        )
}

/// Clean centered minimal buffering indicator pill when `libmpv` reports `paused-for-cache`.
pub(crate) fn render_buffering_pill() -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Keystroke, Modifiers};

    #[test]
    fn player_hotkeys_ignore_ctrl_chords_except_stats() {
        let ctrl_c = KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers {
                    control: true,
                    ..Default::default()
                },
                key: "c".into(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(map_player_hotkey(&ctrl_c), None);

        let plain_c = KeyDownEvent {
            keystroke: Keystroke {
                modifiers: Modifiers::default(),
                key: "c".into(),
                key_char: Some("c".into()),
            },
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(
            map_player_hotkey(&plain_c),
            Some(PlayerHotkey::ToggleSubtitles)
        );
    }

    #[test]
    fn hud_autohide_holds_during_timeline_hover_and_resumes_after_exit() {
        let mut st = CinemaPlayerState {
            last_activity: Instant::now() - Duration::from_millis(PLAYER_HUD_AUTO_HIDE_MS + 500),
            hover_timeline_seconds: Some(42.0),
            ..Default::default()
        };
        assert!(!st.update_auto_hide(false, false));
        assert!(st.hud_visible);

        // Clearing hover allows auto-hide to complete cleanly.
        st.hover_timeline_seconds = None;
        assert!(st.update_auto_hide(false, false));
        assert!(!st.hud_visible);
    }
}
