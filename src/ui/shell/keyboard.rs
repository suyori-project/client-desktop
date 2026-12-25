//! Global keyboard navigation and focused text input routing for `RootView`.

#![forbid(unsafe_code)]

use std::time::Instant;

use gpui::{Context, KeyDownEvent, Window};

use super::focus::ActiveTextInput;
use super::nav_rail::NavDestination;
use super::root_view::{RootView, Route};
use crate::ui::components::text_input::TextKeyAction;
use crate::ui::player::cinema_player::map_player_hotkey;
use crate::ui::worker::WorkerRequest;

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
                if self.room_code_field.handle_key(event, clipboard) != TextKeyAction::Ignored {
                    cx.notify();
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
