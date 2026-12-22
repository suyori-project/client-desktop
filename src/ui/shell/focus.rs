//! Route- and modal-scoped text input focus resolution so hidden inputs never swallow
//! browsing shortcuts or Cinema Player hotkeys.

#![forbid(unsafe_code)]

use super::auth_view::AuthStage;
use super::nav_rail::NavDestination;
use super::root_view::{RootView, Route};
use crate::ui::player::popovers::PlayerPopover;
use crate::ui::views::detail::title_details::DetailPopover;
use crate::ui::views::settings_modal::SettingsTab;

/// Which single-line text input is actively visible and focused for keyboard routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActiveTextInput {
    ServerAddress,
    DiscoverSearch,
    LibraryFilter,
    DetailNotes,
    NewProfile,
    RoomCode,
}

/// Resolve the active text input ONLY when its owning route, stage, modal, or popover is visible.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_active_text_input(
    route: &Route,
    auth_stage: &AuthStage,
    settings_open: bool,
    settings_tab: SettingsTab,
    selector_open: bool,
    detail_popover: Option<DetailPopover>,
    player_popover: Option<PlayerPopover>,
    server_focused: bool,
    search_focused: bool,
    library_focused: bool,
    notes_focused: bool,
    new_profile_focused: bool,
    room_code_focused: bool,
) -> Option<ActiveTextInput> {
    if settings_open {
        return (settings_tab == SettingsTab::Profiles && new_profile_focused)
            .then_some(ActiveTextInput::NewProfile);
    }
    if selector_open {
        return None;
    }
    match route {
        Route::Auth => (matches!(auth_stage, AuthStage::ServerAddress) && server_focused)
            .then_some(ActiveTextInput::ServerAddress),
        Route::Browse(NavDestination::Discover) => {
            search_focused.then_some(ActiveTextInput::DiscoverSearch)
        }
        Route::Browse(NavDestination::Library) => {
            library_focused.then_some(ActiveTextInput::LibraryFilter)
        }
        Route::TitleDetails(_) => (detail_popover == Some(DetailPopover::EditNotes)
            && notes_focused)
            .then_some(ActiveTextInput::DetailNotes),
        Route::Player => (player_popover == Some(PlayerPopover::WatchTogether)
            && room_code_focused)
            .then_some(ActiveTextInput::RoomCode),
        Route::Browse(_) => None,
    }
}

impl RootView {
    /// Clear focus from every single-line text field so hidden inputs never capture keys.
    pub(crate) fn blur_all_fields(&mut self) {
        self.server_field.focused = false;
        self.search_field.focused = false;
        self.library_filter_field.focused = false;
        self.notes_field.focused = false;
        self.new_profile_field.focused = false;
        self.room_code_field.focused = false;
    }

    /// Return whichever visible text field currently owns keyboard input, if any.
    pub(super) fn active_text_input(&self) -> Option<ActiveTextInput> {
        resolve_active_text_input(
            &self.route,
            &self.auth_stage,
            self.settings_open,
            self.settings_tab,
            self.selector.open,
            self.detail.open_popover,
            self.player_state.open_popover,
            self.server_field.focused,
            self.search_field.focused,
            self.library_filter_field.focused,
            self.notes_field.focused,
            self.new_profile_field.focused,
            self.room_code_field.focused,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::player::cinema_player::{PlayerHotkey, map_player_hotkey};
    use gpui::{KeyDownEvent, Keystroke, Modifiers};

    #[test]
    fn stale_server_focus_never_swallows_player_hotkeys() {
        // Even if server_field or browse fields remained focused, Route::Player ignores them.
        let target = resolve_active_text_input(
            &Route::Player,
            &AuthStage::ServerAddress,
            false,
            SettingsTab::Playback,
            false,
            None,
            None,
            true,
            true,
            true,
            true,
            true,
            false,
        );
        assert_eq!(target, None);

        for (key, expected) in [
            ("space", PlayerHotkey::TogglePause),
            ("k", PlayerHotkey::TogglePause),
            ("left", PlayerHotkey::SeekDelta(-10)),
            ("right", PlayerHotkey::SeekDelta(10)),
            ("m", PlayerHotkey::ToggleMute),
            ("f", PlayerHotkey::ToggleFullscreen),
            ("c", PlayerHotkey::ToggleSubtitles),
            ("s", PlayerHotkey::SkipSegment),
            ("v", PlayerHotkey::ToggleVersions),
            ("i", PlayerHotkey::ToggleStats),
            ("escape", PlayerHotkey::EscapeLayer),
        ] {
            let ev = KeyDownEvent {
                keystroke: Keystroke {
                    modifiers: Modifiers::default(),
                    key: key.into(),
                    key_char: None,
                },
                is_held: false,
                prefer_character_input: false,
            };
            assert_eq!(map_player_hotkey(&ev), Some(expected));
        }
    }

    #[test]
    fn focused_field_routes_only_on_its_owning_screen_or_modal() {
        assert_eq!(
            resolve_active_text_input(
                &Route::Browse(NavDestination::Discover),
                &AuthStage::ServerAddress,
                false,
                SettingsTab::Playback,
                false,
                None,
                None,
                true,
                true,
                false,
                false,
                false,
                false,
            ),
            Some(ActiveTextInput::DiscoverSearch)
        );
        assert_eq!(
            resolve_active_text_input(
                &Route::Player,
                &AuthStage::ServerAddress,
                false,
                SettingsTab::Playback,
                false,
                None,
                Some(PlayerPopover::WatchTogether),
                true,
                false,
                false,
                false,
                false,
                true,
            ),
            Some(ActiveTextInput::RoomCode)
        );
    }
}
