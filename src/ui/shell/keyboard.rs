//! Global keyboard navigation and focused text input routing for `RootView`.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{Context, KeyDownEvent, Window};

use super::focus::ActiveTextInput;
use super::nav_rail::NavDestination;
use super::root_view::{RootView, Route};
use crate::ui::components::text_input::TextKeyAction;
use crate::ui::worker::WorkerRequest;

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

impl RootView {
    pub(super) fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clipboard = cx.read_from_clipboard().and_then(|item| item.text());

        // 1. Route text input ONLY to a focused field whose owning route/stage/popover is active.
        match self.active_text_input() {
            Some(ActiveTextInput::ServerAddress) => {
                match self.server_field.handle_key(event, clipboard) {
                    TextKeyAction::Submit => self.connect_server(cx),
                    TextKeyAction::Changed | TextKeyAction::Escape => cx.notify(),
                    TextKeyAction::Ignored => {}
                }
                return;
            }
            Some(ActiveTextInput::DiscoverSearch) => {
                match self.search_field.handle_key(event, clipboard) {
                    TextKeyAction::Submit => {
                        let q = self.search_field.value.trim().to_owned();
                        if !q.is_empty() {
                            let seq = self.search_load.begin(Instant::now());
                            if self.search_results.is_empty() {
                                self.schedule_skeleton_reveal(cx);
                            }
                            self.send(WorkerRequest::Search {
                                query: q,
                                domain: self.discover_filters.domain,
                                seq,
                            });
                        }
                        cx.notify();
                    }
                    TextKeyAction::Changed | TextKeyAction::Escape => cx.notify(),
                    TextKeyAction::Ignored => {}
                }
                return;
            }
            Some(ActiveTextInput::LibraryFilter) => {
                if self.library_filter_field.handle_key(event, clipboard) != TextKeyAction::Ignored
                {
                    cx.notify();
                }
                return;
            }
            Some(ActiveTextInput::DetailNotes) => {
                if self.notes_field.handle_key(event, clipboard) != TextKeyAction::Ignored {
                    cx.notify();
                }
                return;
            }
            Some(ActiveTextInput::NewProfile) => {
                if self.new_profile_field.handle_key(event, clipboard) != TextKeyAction::Ignored {
                    cx.notify();
                }
                return;
            }
            Some(ActiveTextInput::RoomCode) => {
                match self.room_code_field.handle_key(event, clipboard) {
                    TextKeyAction::Submit => {
                        let code = self.room_code_field.value.trim().to_owned();
                        if !code.is_empty() {
                            self.room_code_field.focused = false;
                            let sample = {
                                let vp = self.video_player.borrow();
                                vp.state.progress().unwrap_or(crate::app::PlaybackProgress {
                                    position_seconds: vp.state.position.unwrap_or(0.0),
                                    duration_seconds: vp.state.duration.unwrap_or(0.0),
                                    paused: vp.state.paused,
                                })
                            };
                            self.send(WorkerRequest::JoinRoom {
                                room_id: code,
                                sample,
                            });
                            cx.notify();
                        }
                    }
                    TextKeyAction::Changed | TextKeyAction::Escape => cx.notify(),
                    TextKeyAction::Ignored => {}
                }
                return;
            }
            None => {}
        }

        // 2. Cinema Player hotkeys (suppressed when external modals are open except Esc).
        if self.route == Route::Player {
            if let Some(hotkey) = map_player_hotkey(event) {
                self.dispatch_player_hotkey(hotkey, window, cx);
            }
            return;
        }

        // 3. Global browsing shortcuts (`/` or `Ctrl+K` focuses Search, `Esc` closes modals/back).
        let ks = &event.keystroke;
        let ctrl_or_cmd = ks.modifiers.control || ks.modifiers.platform;
        if (ks.key == "/" && !ctrl_or_cmd) || (ks.key == "k" && ctrl_or_cmd) {
            if self.route != Route::Auth {
                self.navigate_to(NavDestination::Discover, cx);
                self.search_field.focused = true;
                cx.notify();
            }
        } else if ks.key == "escape" {
            self.blur_all_fields();
            if self.selector.open {
                self.selector.open = false;
            } else if self.settings_open {
                self.settings_open = false;
            } else if self.avatar_popover_open {
                self.avatar_popover_open = false;
            } else if self.library.conflicts_drawer_open {
                self.library.conflicts_drawer_open = false;
            } else if self.detail.open_popover.is_some() {
                self.detail.open_popover = None;
            } else if self.detail.open_episode_menu.is_some() {
                self.detail.open_episode_menu = None;
            } else if matches!(self.route, Route::TitleDetails(_)) {
                self.go_back_to_browse(cx);
                return;
            }
            cx.notify();
        }
    }
}
