//! Atmospheric Full-Bleed Obsidian Sign-In & Server Connect Gate (Option C).
//!
//! Plain user-facing copy only: `Server address`, `Continue`, `Sign in with <Name>`,
//! `Who's watching?`. Zero protocol jargon (`PKCE`, `OIDC`, `S256`, `Server Public API URL`).

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, div, prelude::*, px};
use suyori_contracts::suyori::api::v1::{AuthProviderInfo, BeginDeviceLoginResponse, Profile};
use url::Url;

use crate::ui::components::action_pill::{primary_pill, secondary_pill};
use crate::ui::components::text_input::{TextFieldState, text_field_box};
use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{RADIUS_LG, RADIUS_XL, THEME, auth_vignette, tabular_nums};

/// Discrete steps of the minimal-friction desktop auth flow.
#[derive(Clone)]
pub(crate) enum AuthStage {
    ServerAddress,
    SignIn {
        server_host: String,
        providers: Vec<AuthProviderInfo>,
    },
    AwaitingBrowser {
        #[allow(dead_code)]
        server_host: String,
        auth_url: Url,
    },
    DeviceCode {
        #[allow(dead_code)]
        server_host: String,
        plugin_id: String,
        device: BeginDeviceLoginResponse,
    },
    ProfilePicker {
        profiles: Vec<Profile>,
    },
}

/// Render the centered obsidian sign-in gate (`max-width: 360px` column).
pub(crate) fn render_auth_gate(
    stage: &AuthStage,
    busy: bool,
    error: Option<&str>,
    actions: AuthActions,
) -> Div {
    let wordmark = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(10.0))
        .mb(px(28.0))
        .child(icon(IconName::Logo, 30.0, THEME.brand_accent))
        .child(
            div()
                .text_size(px(24.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(THEME.text_primary)
                .child("Suyori"),
        );

    let body: AnyElement = match stage {
        AuthStage::ServerAddress => div()
            .w_full()
            .p(px(24.0))
            .rounded(RADIUS_XL)
            .bg(THEME.surface_elevated)
            .border_1()
            .border_color(THEME.border_subtle)
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(THEME.text_secondary)
                    .child("Server address"),
            )
            .child(actions.server_input_wrap)
            .when_some(error, |d, msg| {
                d.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(THEME.status_error)
                        .child(msg.to_owned()),
                )
            })
            .child(div().pt(px(4.0)).child(actions.primary_action))
            .into_any_element(),

        AuthStage::SignIn {
            server_host,
            providers,
        } => {
            let mut col = div()
                .w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .mb(px(6.0))
                        .text_size(px(13.0))
                        .text_color(THEME.text_secondary)
                        .child(server_host.clone())
                        .child("·")
                        .child(actions.change_server),
                );
            if providers.is_empty() {
                col = col
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(THEME.text_secondary)
                            .child("Sign-in isn't set up on this server yet."),
                    )
                    .child(actions.primary_action);
            } else {
                for btn in actions.provider_buttons {
                    col = col.child(btn);
                }
            }
            if let Some(device_link) = actions.device_link {
                col = col.child(div().pt(px(4.0)).child(device_link));
            }
            if let Some(msg) = error {
                col = col.child(
                    div()
                        .pt(px(4.0))
                        .text_size(px(12.0))
                        .text_color(THEME.status_error)
                        .child(msg.to_owned()),
                );
            }
            col.into_any_element()
        }

        AuthStage::AwaitingBrowser { auth_url, .. } => {
            let host = auth_url.host_str().unwrap_or("your browser").to_owned();
            div()
                .w_full()
                .p(px(24.0))
                .rounded(RADIUS_XL)
                .bg(THEME.surface_elevated)
                .border_1()
                .border_color(THEME.border_subtle)
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(THEME.text_primary)
                        .child("Finish signing in using your browser"),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(THEME.brand_accent)
                        .child(host),
                )
                .when_some(error, |d, msg| {
                    d.child(
                        div()
                            .text_size(px(12.0))
                            .text_color(THEME.status_error)
                            .child(msg.to_owned()),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .pt(px(8.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(actions.primary_action)
                        .child(actions.secondary_action),
                )
                .into_any_element()
        }

        AuthStage::DeviceCode { device, .. } => div()
            .w_full()
            .p(px(24.0))
            .rounded(RADIUS_XL)
            .bg(THEME.surface_elevated)
            .border_1()
            .border_color(THEME.border_subtle)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .text_color(THEME.text_secondary)
                    .child("Enter this code on another device"),
            )
            .child(
                div()
                    .px(px(20.0))
                    .py(px(10.0))
                    .rounded(RADIUS_LG)
                    .bg(THEME.surface_overlay)
                    .text_size(px(26.0))
                    .font_weight(FontWeight::BOLD)
                    .font_features(tabular_nums())
                    .text_color(THEME.text_primary)
                    .child(device.user_code.clone()),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(THEME.brand_accent)
                    .child(device.verification_uri.clone()),
            )
            .when_some(error, |d, msg| {
                d.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(THEME.status_error)
                        .child(msg.to_owned()),
                )
            })
            .child(div().pt(px(8.0)).child(actions.secondary_action))
            .into_any_element(),

        AuthStage::ProfilePicker { .. } => div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(20.0))
            .child(
                div()
                    .text_size(px(22.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(THEME.text_primary)
                    .child("Who's watching?"),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(16.0))
                    .children(actions.profile_tiles),
            )
            .into_any_element(),
    };

    div()
        .size_full()
        .bg(THEME.canvas_base)
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .child(div().absolute().inset_0().bg(auth_vignette()))
        .child(
            div()
                .relative()
                .w(px(if matches!(stage, AuthStage::ProfilePicker { .. }) {
                    560.0
                } else {
                    360.0
                }))
                .px(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .child(wordmark)
                .child(body)
                .when(busy, |d| {
                    d.child(
                        div()
                            .pt(px(12.0))
                            .text_size(px(12.0))
                            .text_color(THEME.text_tertiary)
                            .child("Connecting…"),
                    )
                }),
        )
}

/// Interactive button slots passed into [`render_auth_gate`].
pub(crate) struct AuthActions {
    pub server_input_wrap: AnyElement,
    pub primary_action: AnyElement,
    pub secondary_action: AnyElement,
    pub change_server: AnyElement,
    pub device_link: Option<AnyElement>,
    pub provider_buttons: Vec<AnyElement>,
    pub profile_tiles: Vec<AnyElement>,
}

/// Helper building the clickable server address text box.
pub(crate) fn server_address_box(field: &TextFieldState) -> gpui::Stateful<Div> {
    text_field_box("auth-server-input", field, None)
}

/// Helper building a sign-in provider pill (`first` uses primary white, others secondary).
pub(crate) fn provider_sign_in_pill(idx: usize, display_name: &str) -> gpui::Stateful<Div> {
    let label = if display_name.trim().is_empty() {
        "Sign in".to_owned()
    } else {
        format!("Sign in with {display_name}")
    };
    let id = format!("auth-provider-{idx}");
    if idx == 0 {
        primary_pill(id, label, None).w_full()
    } else {
        secondary_pill(id, label, None).w_full()
    }
}
