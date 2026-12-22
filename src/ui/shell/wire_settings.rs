//! `RootView` render wiring for the tabbed Settings modal (`Playback`, `Profiles`, `Trackers`).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Context, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::{PlaybackPreferences, StreamSelectionMode};

use super::root_view::RootView;
use crate::ui::components::action_pill::{filter_chip, icon_button, primary_pill, secondary_pill};
use crate::ui::components::text_input::text_field_box;
use crate::ui::icons::{IconName, icon};
use crate::ui::player::stream_selector::modal_backdrop_overlay;
use crate::ui::theme::{RADIUS_MD, THEME};
use crate::ui::views::settings_modal::{
    SettingsTab, profile_row, render_settings_modal, segment_pill, settings_tab_row,
    settings_toggle_row, stream_mode_segmented, tracker_row,
};
use crate::ui::worker::WorkerRequest;

impl RootView {
    pub(super) fn render_settings_overlay(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let close_btn = icon_button("settings-close", IconName::X, 34.0, false)
            .on_click(cx.listener(|this, _, _, cx| {
                this.blur_all_fields();
                this.settings_open = false;
                cx.notify();
            }))
            .into_any_element();

        let tab_buttons: Vec<AnyElement> = SettingsTab::ALL
            .into_iter()
            .map(|tab| {
                settings_tab_row(tab, self.settings_tab == tab)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.settings_tab = tab;
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();

        let sign_out_btn = div()
            .id("settings-sign-out")
            .h(px(36.0))
            .px(px(12.0))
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
            .on_click(cx.listener(|this, _, _, cx| this.sign_out(cx)))
            .into_any_element();

        let body: AnyElement = match self.settings_tab {
            SettingsTab::Playback => {
                let prefs = self
                    .active_profile()
                    .and_then(|p| p.playback_preferences.as_option())
                    .cloned()
                    .unwrap_or_default();
                let mode = self.current_stream_mode();
                let p_auto = prefs.clone();
                let auto_btn = segment_pill(
                    "pref-mode-auto",
                    "Play best match",
                    mode == StreamSelectionMode::AutoBest,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = p_auto.clone();
                    next.stream_selection_mode = Some(StreamSelectionMode::AutoBest.into());
                    this.send(WorkerRequest::UpdatePreferences(next));
                    cx.notify();
                }))
                .into_any_element();

                let p_choose = prefs.clone();
                let choose_btn = segment_pill(
                    "pref-mode-choose",
                    "Always choose",
                    mode == StreamSelectionMode::AlwaysChoose,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let mut next = p_choose.clone();
                    next.stream_selection_mode = Some(StreamSelectionMode::AlwaysChoose.into());
                    this.send(WorkerRequest::UpdatePreferences(next));
                    cx.notify();
                }))
                .into_any_element();

                let p_orig = prefs.clone();
                let p_intro = prefs.clone();
                let p_outro = prefs.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(stream_mode_segmented(mode, auto_btn, choose_btn))
                    .child(div().w_full().h(px(1.0)).bg(THEME.border_subtle))
                    .child(
                        settings_toggle_row(
                            "pref-orig-audio",
                            "Prefer original audio",
                            "Select original language audio tracks when available.",
                            prefs.prefer_original_audio,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut next = p_orig.clone();
                            next.prefer_original_audio = !next.prefer_original_audio;
                            this.send(WorkerRequest::UpdatePreferences(next));
                            cx.notify();
                        })),
                    )
                    .child(
                        settings_toggle_row(
                            "pref-auto-intro",
                            "Auto-skip intro",
                            "Automatically jump past opening credits when markers exist.",
                            prefs.auto_skip_intro,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut next = p_intro.clone();
                            next.auto_skip_intro = !next.auto_skip_intro;
                            this.player_state.auto_skip_intro = next.auto_skip_intro;
                            this.send(WorkerRequest::UpdatePreferences(next));
                            cx.notify();
                        })),
                    )
                    .child(
                        settings_toggle_row(
                            "pref-auto-outro",
                            "Auto-skip outro",
                            "Automatically skip ending credits when markers exist.",
                            prefs.auto_skip_outro,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut next = p_outro.clone();
                            next.auto_skip_outro = !next.auto_skip_outro;
                            this.player_state.auto_skip_outro = next.auto_skip_outro;
                            this.send(WorkerRequest::UpdatePreferences(next));
                            cx.notify();
                        })),
                    )
                    .into_any_element()
            }
            SettingsTab::Profiles => {
                let mut rows = Vec::new();
                for (i, p) in self.profiles.iter().enumerate() {
                    let pid = p.profile_id.clone();
                    let is_active = self.active_profile_id.as_deref() == Some(pid.as_str());
                    let mut actions = Vec::new();
                    if !is_active {
                        let pid_sw = pid.clone();
                        actions.push(
                            filter_chip(format!("prof-sw-{i}"), "Switch", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.active_profile_id = Some(pid_sw.clone());
                                    this.shelves_by_placement.clear();
                                    this.send(WorkerRequest::SelectProfile(pid_sw.clone()));
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                    }
                    if !p.is_default {
                        let pid_def = pid.clone();
                        let pid_del = pid.clone();
                        actions.push(
                            filter_chip(format!("prof-def-{i}"), "Set default", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.send(WorkerRequest::UpdateProfile {
                                        profile_id: pid_def.clone(),
                                        name: None,
                                        make_default: true,
                                    });
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                        actions.push(
                            filter_chip(format!("prof-del-{i}"), "Delete", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.send(WorkerRequest::DeleteProfile(pid_del.clone()));
                                    cx.notify();
                                }))
                                .into_any_element(),
                        );
                    }
                    rows.push(profile_row(p, is_active, actions).into_any_element());
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .children(rows)
                    .child(
                        div()
                            .pt(px(8.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                text_field_box("new-profile-input", &self.new_profile_field, None)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.blur_all_fields();
                                        this.new_profile_field.focused = true;
                                        cx.notify();
                                    })),
                            )
                            .child(primary_pill("create-profile-btn", "Create", None).on_click(
                                cx.listener(|this, _, _, cx| {
                                    let name = this.new_profile_field.value.trim().to_owned();
                                    if !name.is_empty() {
                                        this.new_profile_field.value.clear();
                                        this.new_profile_field.focused = false;
                                        this.send(WorkerRequest::CreateProfile(name));
                                        cx.notify();
                                    }
                                }),
                            )),
                    )
                    .into_any_element()
            }
            SettingsTab::Trackers => {
                let links = self
                    .active_profile()
                    .map(|p| p.tracker_links.clone())
                    .unwrap_or_default();
                let mut rows = Vec::new();
                for (i, prov) in self.available_trackers.iter().enumerate() {
                    let linked = links.iter().find(|l| l.plugin_id == prov.plugin_id);
                    let pid = prov.plugin_id.clone();
                    let btn = if linked.is_some() {
                        filter_chip(format!("trk-unlink-{i}"), "Unlink", false)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(WorkerRequest::UnlinkTracker(pid.clone()));
                                cx.notify();
                            }))
                            .into_any_element()
                    } else {
                        filter_chip(format!("trk-link-{i}"), "Connect", true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.send(WorkerRequest::StartTrackerOAuth(pid.clone()));
                                cx.notify();
                            }))
                            .into_any_element()
                    };
                    rows.push(
                        tracker_row(prov, linked.map(|l| l.account_handle.as_str()), btn)
                            .into_any_element(),
                    );
                }
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .when(rows.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(14.0))
                                .text_color(THEME.text_tertiary)
                                .child("No external trackers configured on this server."),
                        )
                    })
                    .children(rows)
                    .child(
                        div().pt(px(8.0)).child(
                            secondary_pill(
                                "settings-sync-now",
                                "Sync now",
                                Some(IconName::RefreshCw),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.send(WorkerRequest::TriggerSync);
                                cx.notify();
                            })),
                        ),
                    )
                    .into_any_element()
            }
        };

        let _ = PlaybackPreferences::default;
        let modal = render_settings_modal(
            self.settings_tab,
            tab_buttons,
            close_btn,
            body,
            sign_out_btn,
        );
        modal_backdrop_overlay("settings-modal-backdrop", modal.into_any_element())
            .on_click(cx.listener(|this, _, _, cx| {
                this.blur_all_fields();
                this.settings_open = false;
                cx.notify();
            }))
            .into_any_element()
    }
}
