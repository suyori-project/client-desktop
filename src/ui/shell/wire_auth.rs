//! `RootView` render wiring for Auth Gate and slim `60px` Navigation Rail.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};

use super::auth_view::{
    AuthActions, AuthStage, provider_sign_in_pill, render_auth_gate, server_address_box,
};
use super::nav_rail::{NavDestination, profile_avatar_button, rail_nav_item, render_nav_rail};
use super::root_view::{RootView, Route};
use crate::ui::components::action_pill::{primary_pill, secondary_pill};
use crate::ui::icons::{IconName, icon};
use crate::ui::session_store::session_key_url;
use crate::ui::theme::{RADIUS_FULL, RADIUS_LG, RADIUS_MD, THEME, shadow_popover};
use crate::ui::views::library_view::LibraryState;
use crate::ui::worker::{WORKER_SHUTDOWN_TIMEOUT, WorkerRequest};

impl RootView {
    pub(super) fn render_auth_screen(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let stage = self.auth_stage.clone();
        let server_input = server_address_box(&self.server_field)
            .on_click(cx.listener(|this, _, _, cx| {
                this.blur_all_fields();
                this.server_field.focused = true;
                cx.notify();
            }))
            .into_any_element();

        let busy = self.auth_busy;
        let primary_action = match &stage {
            AuthStage::ServerAddress => {
                let label = if busy { "Connecting…" } else { "Continue" };
                let btn = primary_pill("auth-continue", label, None).w_full();
                if busy {
                    btn.opacity(0.65).into_any_element()
                } else {
                    btn.on_click(cx.listener(|this, _, _, cx| this.connect_server(cx)))
                        .into_any_element()
                }
            }
            AuthStage::SignIn { .. } => secondary_pill("auth-retry", "Retry", None)
                .w_full()
                .on_click(cx.listener(|this, _, _, cx| this.connect_server(cx)))
                .into_any_element(),
            AuthStage::AwaitingBrowser { auth_url, .. } => {
                let reopen = auth_url.as_str().to_owned();
                primary_pill("auth-reopen-browser", "Open browser again", None)
                    .w_full()
                    .on_click(move |_, _, _| {
                        let _ = open::that_detached(&reopen);
                    })
                    .into_any_element()
            }
            _ => div().into_any_element(),
        };

        let secondary_action = secondary_pill("auth-cancel", "Cancel", None)
            .w_full()
            .on_click(cx.listener(|this, _, _, cx| {
                this.blur_all_fields();
                if matches!(this.auth_stage, AuthStage::AwaitingBrowser { .. }) {
                    this.connect_gen = this.connect_gen.wrapping_add(1);
                    if let Some(old) = this.worker.take() {
                        old.abort_now();
                    }
                }
                this.auth_stage = AuthStage::ServerAddress;
                this.auth_busy = false;
                this.auth_error = None;
                this.server_field.focused = true;
                cx.notify();
            }))
            .into_any_element();

        let change_server = div()
            .id("auth-change-server")
            .text_color(THEME.brand_accent)
            .cursor_pointer()
            .child("Change")
            .on_click(cx.listener(|this, _, _, cx| {
                this.blur_all_fields();
                this.auth_stage = AuthStage::ServerAddress;
                this.auth_error = None;
                this.server_field.focused = true;
                cx.notify();
            }))
            .into_any_element();

        let mut provider_buttons = Vec::new();
        let mut device_link = None;
        if let AuthStage::SignIn { providers, .. } = &stage {
            for (idx, prov) in providers.iter().enumerate() {
                if prov.supports_oidc_pkce {
                    let pid = prov.plugin_id.clone();
                    let btn = provider_sign_in_pill(idx, &prov.display_name);
                    provider_buttons.push(if busy {
                        btn.opacity(0.65).into_any_element()
                    } else {
                        btn.on_click(cx.listener(move |this, _, _, cx| {
                            if this.auth_busy {
                                return;
                            }
                            this.blur_all_fields();
                            this.auth_busy = true;
                            this.auth_error = None;
                            this.send(WorkerRequest::Login(pid.clone()));
                            cx.notify();
                        }))
                        .into_any_element()
                    });
                }
            }
            if let Some(dev_prov) = providers.iter().find(|p| p.supports_device_flow) {
                let pid = dev_prov.plugin_id.clone();
                device_link = Some(
                    div()
                        .id("auth-device-code-link")
                        .text_size(px(13.0))
                        .text_color(THEME.text_secondary)
                        .hover(|s| s.text_color(THEME.text_primary))
                        .cursor_pointer()
                        .child("Sign in with a code")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.auth_busy {
                                return;
                            }
                            this.blur_all_fields();
                            this.auth_busy = true;
                            this.auth_error = None;
                            this.send(WorkerRequest::BeginDeviceLogin(pid.clone()));
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
        }

        let mut profile_tiles = Vec::new();
        if let AuthStage::ProfilePicker { profiles } = &stage {
            for (idx, profile) in profiles.iter().enumerate() {
                let pid = profile.profile_id.clone();
                let initial = profile
                    .name
                    .chars()
                    .next()
                    .map(|c| c.to_uppercase().to_string())
                    .unwrap_or_else(|| "P".to_owned());
                profile_tiles.push(
                    div()
                        .id(format!("pick-profile-{idx}"))
                        .w(px(128.0))
                        .p(px(16.0))
                        .rounded(RADIUS_LG)
                        .bg(THEME.surface_elevated)
                        .border_1()
                        .border_color(THEME.border_subtle)
                        .hover(|s| s.bg(THEME.surface_interactive))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(10.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.route = Route::Browse(NavDestination::Home);
                            this.switch_active_profile(pid.clone(), cx);
                        }))
                        .child(
                            div()
                                .w(px(56.0))
                                .h(px(56.0))
                                .rounded(RADIUS_FULL)
                                .bg(THEME.surface_interactive)
                                .text_size(px(22.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(THEME.text_primary)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(initial),
                        )
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(THEME.text_primary)
                                .child(profile.name.clone()),
                        )
                        .into_any_element(),
                );
            }
        }

        render_auth_gate(
            &stage,
            self.auth_busy,
            self.auth_error.as_deref(),
            AuthActions {
                server_input_wrap: server_input,
                primary_action,
                secondary_action,
                change_server,
                device_link,
                provider_buttons,
                profile_tiles,
            },
        )
        .into_any_element()
    }

    pub(super) fn render_shell_rail(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let active_dest = match self.route {
            Route::Browse(d) => Some(d),
            _ => None,
        };
        let logo_btn = div()
            .id("nav-logo")
            .w(px(36.0))
            .h(px(36.0))
            .rounded(RADIUS_MD)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.navigate_to(NavDestination::Home, cx)))
            .child(icon(IconName::Logo, 24.0, THEME.brand_accent))
            .into_any_element();

        let has_conflicts = !self.library.conflicts.is_empty();
        let nav_items: Vec<AnyElement> = NavDestination::ALL
            .into_iter()
            .map(|dest| {
                let badge = (dest == NavDestination::Library && has_conflicts)
                    .then_some(THEME.status_warning);
                rail_nav_item(dest.id(), dest.icon(), active_dest == Some(dest), badge)
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate_to(dest, cx)))
                    .into_any_element()
            })
            .collect();

        let offline_btn = (self.pending_queue_count > 0).then(|| {
            rail_nav_item(
                "nav-offline-sync",
                IconName::RefreshCw,
                false,
                Some(THEME.status_warning),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.send(WorkerRequest::RetryQueue);
                this.show_toast("Syncing saved progress…", false);
                cx.notify();
            }))
            .into_any_element()
        });

        let settings_btn =
            rail_nav_item("nav-settings", IconName::Settings, self.settings_open, None)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.settings_open = !this.settings_open;
                    this.avatar_popover_open = false;
                    cx.notify();
                }))
                .into_any_element();

        let initial = self
            .active_profile()
            .and_then(|p| p.name.chars().next())
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "U".to_owned());

        let mut avatar_wrap = div()
            .relative()
            .child(
                profile_avatar_button(&initial).on_click(cx.listener(|this, _, _, cx| {
                    this.avatar_popover_open = !this.avatar_popover_open;
                    cx.notify();
                })),
            );
        if self.avatar_popover_open {
            let mut menu = div()
                .absolute()
                .left(px(52.0))
                .bottom(px(0.0))
                .w(px(196.0))
                .p(px(8.0))
                .rounded(RADIUS_LG)
                .bg(THEME.surface_overlay)
                .border_1()
                .border_color(THEME.border_default)
                .shadow(shadow_popover())
                .flex()
                .flex_col()
                .gap(px(4.0));
            for (idx, prof) in self.profiles.iter().enumerate() {
                let pid = prof.profile_id.clone();
                let is_cur = self.active_profile_id.as_deref() == Some(pid.as_str());
                menu = menu.child(
                    div()
                        .id(format!("quick-prof-{idx}"))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(RADIUS_MD)
                        .bg(if is_cur {
                            THEME.surface_interactive
                        } else {
                            gpui::rgba(0x0000_0000)
                        })
                        .hover(|s| s.bg(THEME.surface_interactive))
                        .cursor_pointer()
                        .text_size(px(13.0))
                        .text_color(THEME.text_primary)
                        .child(prof.name.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.switch_active_profile(pid.clone(), cx);
                        })),
                );
            }
            menu = menu
                .child(
                    div()
                        .w_full()
                        .h(px(1.0))
                        .my(px(4.0))
                        .bg(THEME.border_subtle),
                )
                .child(
                    div()
                        .id("quick-sign-out")
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(RADIUS_MD)
                        .hover(|s| s.bg(THEME.surface_interactive))
                        .cursor_pointer()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_size(px(13.0))
                        .text_color(THEME.status_error)
                        .child(icon(IconName::LogOut, 15.0, THEME.status_error))
                        .child("Sign out")
                        .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx))),
                );
            avatar_wrap = avatar_wrap.child(menu);
        }

        render_nav_rail(
            logo_btn,
            nav_items,
            offline_btn,
            settings_btn,
            avatar_wrap.into_any_element(),
        )
        .into_any_element()
    }

    pub(crate) fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.connect_gen = self.connect_gen.wrapping_add(1);
        let final_sample = if self.player_state.session.take().is_some() {
            let mut vp = self.video_player.borrow_mut();
            let sample = vp.state.progress().or_else(|| {
                let pos = vp.state.position?;
                let dur = vp.state.duration.unwrap_or(0.0);
                Some(crate::app::PlaybackProgress {
                    position_seconds: pos,
                    duration_seconds: dur,
                    paused: true,
                })
            });
            let _ = vp.stop();
            sample
        } else {
            let _ = self.video_player.borrow_mut().stop();
            None
        };
        if let Some(conn) = self.worker.take() {
            let _ = conn.shutdown(
                self.runtime.handle(),
                final_sample,
                true,
                WORKER_SHUTDOWN_TIMEOUT,
            );
        }
        let key_url = session_key_url(&self.settings.server_url);
        cx.delete_credentials(&key_url).detach();

        self.player_state.reset_for_episode();
        self.player_state.open_popover = None;
        self.player_state.stats_open = false;
        self.player_state.recovery_error = None;
        self.selector.open = false;
        self.profiles.clear();
        self.available_trackers.clear();
        self.active_profile_id = None;
        self.profile_caches.clear();
        self.scroll_handles.clear();
        self.shelves_by_placement.clear();
        self.last_positions.clear();
        self.shelves_load.cancel();
        self.search_load.cancel();
        self.detail.load.cancel();
        self.library = LibraryState::default();
        self.blur_all_fields();
        self.settings_open = false;
        self.avatar_popover_open = false;
        self.auth_stage = AuthStage::ServerAddress;
        self.route = Route::Auth;
        self.server_field.focused = true;
        cx.notify();
    }
}
