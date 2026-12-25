//! Root GPUI window shell, navigation rail, sign-in gate, and route coordinator.

#![forbid(unsafe_code)]

pub(crate) mod auth_view;
#[cfg(test)]
mod capture_fixtures;
#[cfg(test)]
mod capture_playback;
#[cfg(all(test, target_os = "linux"))]
mod capture_tests;
mod focus;
mod keyboard;
pub(crate) mod nav_rail;
mod playback_flow;
mod playback_resume;
#[cfg(test)]
mod player_tests;
mod replies;
pub(crate) mod root_view;
#[cfg(test)]
mod stability_tests;
mod wire_auth;
mod wire_calendar;
mod wire_detail;
mod wire_detail_popover;
mod wire_home;
mod wire_library;
mod wire_player;
mod wire_player_actions;
mod wire_player_hud;
mod wire_player_popovers;
mod wire_selector;
mod wire_settings;

pub(crate) use root_view::RootView;
