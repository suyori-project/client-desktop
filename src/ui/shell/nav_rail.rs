//! Slim `60px` left icon navigation rail for Desktop & Ultrawide viewports.
//!
//! Unmounts completely during Cinema Player playback for 100% video immersion.

#![forbid(unsafe_code)]

use gpui::{AnyElement, Div, FontWeight, SharedString, div, prelude::*, px};

use crate::ui::icons::{IconName, icon};
use crate::ui::theme::{RADIUS_FULL, RADIUS_MD, RAIL_WIDTH, THEME};

/// Primary top-level destinations on the `60px` desktop rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum NavDestination {
    Home,
    Discover,
    Anime,
    Shows,
    Movies,
    Calendar,
    Library,
}

impl NavDestination {
    pub(crate) const ALL: [Self; 7] = [
        Self::Home,
        Self::Discover,
        Self::Anime,
        Self::Shows,
        Self::Movies,
        Self::Calendar,
        Self::Library,
    ];

    pub(crate) const fn icon(self) -> IconName {
        match self {
            Self::Home => IconName::Home,
            Self::Discover => IconName::Search,
            Self::Anime => IconName::Sparkles,
            Self::Shows => IconName::Tv,
            Self::Movies => IconName::Film,
            Self::Calendar => IconName::Calendar,
            Self::Library => IconName::Bookmark,
        }
    }

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Home => "nav-home",
            Self::Discover => "nav-discover",
            Self::Anime => "nav-anime",
            Self::Shows => "nav-shows",
            Self::Movies => "nav-movies",
            Self::Calendar => "nav-calendar",
            Self::Library => "nav-library",
        }
    }

    pub(crate) const fn placement(self) -> Option<&'static str> {
        match self {
            Self::Home => Some("home"),
            Self::Anime => Some("anime_home"),
            Self::Shows => Some("shows_home"),
            Self::Movies => Some("movies_home"),
            _ => None,
        }
    }
}

/// Build one `44×44px` rail icon button with locked `#1F1F26` pill + `#38BDF8` active pip.
pub(crate) fn rail_nav_item(
    id: impl Into<SharedString>,
    ic: IconName,
    active: bool,
    badge_dot: Option<gpui::Rgba>,
) -> gpui::Stateful<Div> {
    let fg = if active {
        THEME.text_primary
    } else {
        THEME.text_tertiary
    };
    let pill_bg = if active {
        THEME.surface_interactive
    } else {
        gpui::rgba(0x0000_0000)
    };

    let mut inner = div()
        .w(px(36.0))
        .h(px(36.0))
        .rounded(RADIUS_MD)
        .bg(pill_bg)
        .hover(|s| {
            s.bg(THEME.surface_interactive)
                .text_color(THEME.text_primary)
        })
        .flex()
        .items_center()
        .justify_center()
        .relative()
        .child(icon(ic, 20.0, fg));

    if let Some(dot_color) = badge_dot {
        inner = inner.child(
            div()
                .absolute()
                .top(px(5.0))
                .right(px(5.0))
                .w(px(7.0))
                .h(px(7.0))
                .rounded(RADIUS_FULL)
                .bg(dot_color),
        );
    }

    let mut wrapper = div()
        .id(id.into())
        .w(px(RAIL_WIDTH))
        .h(px(44.0))
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .child(inner);

    if active {
        wrapper = wrapper.child(
            div()
                .absolute()
                .left(px(0.0))
                .top(px(12.0))
                .w(px(2.0))
                .h(px(20.0))
                .rounded(RADIUS_FULL)
                .bg(THEME.brand_accent),
        );
    }
    wrapper
}

/// Compose the full `60px` left icon rail with top mark, 7 nav destinations, and bottom cluster.
pub(crate) fn render_nav_rail(
    logo_btn: AnyElement,
    nav_items: Vec<AnyElement>,
    offline_btn: Option<AnyElement>,
    settings_btn: AnyElement,
    avatar_btn: AnyElement,
) -> Div {
    let mut bottom = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .pb(px(16.0));
    if let Some(sync_btn) = offline_btn {
        bottom = bottom.child(sync_btn);
    }
    bottom = bottom.child(settings_btn).child(avatar_btn);

    div()
        .w(px(RAIL_WIDTH))
        .h_full()
        .flex_shrink_0()
        .bg(THEME.canvas_base)
        .border_r_1()
        .border_color(THEME.border_subtle)
        .flex()
        .flex_col()
        .items_center()
        .justify_between()
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .pt(px(14.0))
                .gap(px(12.0))
                .child(logo_btn)
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(4.0))
                        .children(nav_items),
                ),
        )
        .child(bottom)
}

/// Clean circular `32×32px` profile avatar button pinned at the bottom of the rail.
pub(crate) fn profile_avatar_button(initial: &str) -> gpui::Stateful<Div> {
    div()
        .id("nav-profile-avatar")
        .w(px(32.0))
        .h(px(32.0))
        .rounded(RADIUS_FULL)
        .bg(THEME.surface_interactive)
        .border_1()
        .border_color(THEME.border_default)
        .hover(|s| s.bg(THEME.surface_interactive_hover))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(THEME.text_primary)
        .cursor_pointer()
        .child(initial.to_owned())
}
