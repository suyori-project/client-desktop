//! Shared Suyori Dark Cinema design tokens mirrored directly from `docs/design/tokens.json`.

#![forbid(unsafe_code)]

use std::sync::Arc;

use gpui::{
    Background, BoxShadow, FontFeatures, Hsla, Pixels, Point, Rgba, linear_color_stop,
    linear_gradient, px, rgba,
};

/// Semantic translucent badge color triplet (`>= 4.5:1` contrast).
#[derive(Debug, Clone, Copy)]
pub(crate) struct BadgePalette {
    pub bg: Rgba,
    pub fg: Rgba,
    pub border: Rgba,
}

/// Complete Dark Cinema design token set matching `tokens.json` (`schemaVersion: 1.0.0`).
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub(crate) struct SuyoriTheme {
    // Canvas
    pub canvas_base: Rgba,
    pub canvas_subtle: Rgba,
    // Surfaces
    pub surface_elevated: Rgba,
    pub surface_overlay: Rgba,
    pub surface_interactive: Rgba,
    pub surface_interactive_hover: Rgba,
    pub surface_frosted: Rgba,
    pub surface_frosted_modal: Rgba,
    pub artwork_fallback: Rgba,
    // Borders
    pub border_subtle: Rgba,
    pub border_default: Rgba,
    pub border_strong: Rgba,
    // Text
    pub text_primary: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub text_disabled: Rgba,
    pub text_inverse: Rgba,
    // Actions
    pub action_primary_bg: Rgba,
    pub action_primary_bg_hover: Rgba,
    pub action_primary_fg: Rgba,
    pub action_secondary_bg: Rgba,
    pub action_secondary_bg_hover: Rgba,
    pub action_secondary_fg: Rgba,
    // Brand
    pub brand_accent: Rgba,
    pub brand_accent_hover: Rgba,
    pub brand_accent_muted: Rgba,
    pub brand_accent_fg: Rgba,
    // Focus
    pub focus_ring: Rgba,
    // Status
    pub status_watching: Rgba,
    pub status_completed: Rgba,
    pub status_plan_to_watch: Rgba,
    pub status_on_hold: Rgba,
    pub status_dropped: Rgba,
    pub status_success: Rgba,
    pub status_warning: Rgba,
    pub status_error: Rgba,
    pub status_info: Rgba,
    // Player
    pub player_progress_track: Rgba,
    pub player_progress_buffer: Rgba,
    pub player_progress_fill: Rgba,
    pub player_card_progress_fill: Rgba,
    pub player_skip_segment: Rgba,
    // Badges
    pub badge_hdr: BadgePalette,
    pub badge_dv: BadgePalette,
    pub badge_cached: BadgePalette,
    pub badge_4k: BadgePalette,
    pub badge_1080p: BadgePalette,
    pub badge_ass: BadgePalette,
    pub badge_dual_audio: BadgePalette,
    pub badge_remux: BadgePalette,
    pub badge_filler: BadgePalette,
    pub badge_neutral: BadgePalette,
    // Modal backdrop
    pub modal_backdrop: Rgba,
}

/// Canonical Dark Cinema theme constant derived from `tokens.json`.
pub(crate) const THEME: SuyoriTheme = SuyoriTheme {
    canvas_base: rgba_const(0x0909_0BFF),
    canvas_subtle: rgba_const(0x0C0C_0FFF),
    surface_elevated: rgba_const(0x1212_16FF),
    surface_overlay: rgba_const(0x1818_1DFF),
    surface_interactive: rgba_const(0x1F1F_26FF),
    surface_interactive_hover: rgba_const(0x2828_32FF),
    surface_frosted: rgba_const(0x1212_16CC),
    surface_frosted_modal: rgba_const(0x1212_16ED),
    artwork_fallback: rgba_const(0x1515_1AFF),
    border_subtle: rgba_const(0xFFFF_FF14),
    border_default: rgba_const(0xFFFF_FF24),
    border_strong: rgba_const(0xFFFF_FF3D),
    text_primary: rgba_const(0xF4F4_F6FF),
    text_secondary: rgba_const(0xA6A8_B3FF),
    text_tertiary: rgba_const(0x8E90_9CFF),
    text_disabled: rgba_const(0x5E60_6BFF),
    text_inverse: rgba_const(0x0909_0BFF),
    action_primary_bg: rgba_const(0xF4F4_F6FF),
    action_primary_bg_hover: rgba_const(0xFFFF_FFFF),
    action_primary_fg: rgba_const(0x0909_0BFF),
    action_secondary_bg: rgba_const(0xFFFF_FF1A),
    action_secondary_bg_hover: rgba_const(0xFFFF_FF29),
    action_secondary_fg: rgba_const(0xF4F4_F6FF),
    brand_accent: rgba_const(0x38BD_F8FF),
    brand_accent_hover: rgba_const(0x7DD3_FCFF),
    brand_accent_muted: rgba_const(0x38BD_F824),
    brand_accent_fg: rgba_const(0x0613_1CFF),
    focus_ring: rgba_const(0xF4F4_F6FF),
    status_watching: rgba_const(0x34D3_99FF),
    status_completed: rgba_const(0x38BD_F8FF),
    status_plan_to_watch: rgba_const(0xA1A1_AAFF),
    status_on_hold: rgba_const(0xFBBF_24FF),
    status_dropped: rgba_const(0xF871_71FF),
    status_success: rgba_const(0x34D3_99FF),
    status_warning: rgba_const(0xFBBF_24FF),
    status_error: rgba_const(0xF871_71FF),
    status_info: rgba_const(0x38BD_F8FF),
    player_progress_track: rgba_const(0xFFFF_FF24),
    player_progress_buffer: rgba_const(0xFFFF_FF47),
    player_progress_fill: rgba_const(0xF4F4_F6FF),
    player_card_progress_fill: rgba_const(0x38BD_F8FF),
    player_skip_segment: rgba_const(0xFBBF_24FF),
    badge_hdr: BadgePalette {
        bg: rgba_const(0xF59E_0B26),
        fg: rgba_const(0xFCD3_4DFF),
        border: rgba_const(0xF59E_0B4D),
    },
    badge_dv: BadgePalette {
        bg: rgba_const(0x818C_F826),
        fg: rgba_const(0xC7D2_FEFF),
        border: rgba_const(0x818C_F84D),
    },
    badge_cached: BadgePalette {
        bg: rgba_const(0x10B9_8126),
        fg: rgba_const(0x6EE7_B7FF),
        border: rgba_const(0x10B9_814D),
    },
    badge_4k: BadgePalette {
        bg: rgba_const(0xFBBF_2426),
        fg: rgba_const(0xFDE6_8AFF),
        border: rgba_const(0xFBBF_244D),
    },
    badge_1080p: BadgePalette {
        bg: rgba_const(0xFFFF_FF14),
        fg: rgba_const(0xE4E4_E7FF),
        border: rgba_const(0xFFFF_FF24),
    },
    badge_ass: BadgePalette {
        bg: rgba_const(0x14B8_A626),
        fg: rgba_const(0x5EEA_D4FF),
        border: rgba_const(0x14B8_A64D),
    },
    badge_dual_audio: BadgePalette {
        bg: rgba_const(0x38BD_F826),
        fg: rgba_const(0x7DD3_FCFF),
        border: rgba_const(0x38BD_F84D),
    },
    badge_remux: BadgePalette {
        bg: rgba_const(0xFB71_8526),
        fg: rgba_const(0xFDA4_AFFF),
        border: rgba_const(0xFB71_854D),
    },
    badge_filler: BadgePalette {
        bg: rgba_const(0xF59E_0B1F),
        fg: rgba_const(0xFBBF_24FF),
        border: rgba_const(0xF59E_0B3D),
    },
    badge_neutral: BadgePalette {
        bg: rgba_const(0xFFFF_FF12),
        fg: rgba_const(0xD4D4_D8FF),
        border: rgba_const(0xFFFF_FF1F),
    },
    modal_backdrop: rgba_const(0x0909_0BD6),
};

/// Navigation rail width from `layout.navigation.railWidthPx`.
pub(crate) const RAIL_WIDTH: f32 = 60.0;
/// Client-side window titlebar height on desktop.
pub(crate) const TITLEBAR_HEIGHT: f32 = 36.0;
/// Auto-hide delay for Cinema Player HUD (`motion.playerHudAutoHideMs`).
pub(crate) const PLAYER_HUD_AUTO_HIDE_MS: u64 = 2800;
/// Standard toast display duration (`motion.toastDurationMs`).
pub(crate) const TOAST_DURATION_MS: u64 = 3000;

/// Primary sans font family (Inter with system CJK fallback handled by platform text system).
pub(crate) const FONT_SANS: &str = "Inter";
/// Monospace font family strictly for subordinate raw filenames & Stats for Nerds.
pub(crate) const FONT_MONO: &str = "JetBrains Mono";

/// OpenType `tnum` feature set for tabular numerals on timestamps, episode numbers, sizes, scores.
pub(crate) fn tabular_nums() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

const fn rgba_const(hex: u32) -> Rgba {
    let r = ((hex >> 24) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let b = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let a = (hex & 0xFF) as f32 / 255.0;
    Rgba { r, g, b, a }
}

/// Top-to-bottom hero scrim (`elevation.scrims.heroBottom`).
pub(crate) fn scrim_hero_bottom() -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgba(0x0909_0B00), 0.15),
        linear_color_stop(rgba(0x0909_0BFF), 1.0),
    )
}

/// Left-to-right hero scrim (`elevation.scrims.heroLeft`).
pub(crate) fn scrim_hero_left() -> Background {
    linear_gradient(
        90.0,
        linear_color_stop(rgba(0x0909_0BEB), 0.0),
        linear_color_stop(rgba(0x0909_0B00), 0.72),
    )
}

/// Card bottom scrim (`elevation.scrims.cardBottom`).
pub(crate) fn scrim_card_bottom() -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgba(0x0909_0B00), 0.35),
        linear_color_stop(rgba(0x0909_0BD1), 1.0),
    )
}

/// Cinema Player top scrim (`elevation.scrims.playerTop`, deepened for crisp contrast on bright scenes).
pub(crate) fn scrim_player_top() -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgba(0x0909_0BF5), 0.0),
        linear_color_stop(rgba(0x0909_0B00), 1.0),
    )
}

/// Cinema Player bottom scrim (`elevation.scrims.playerBottom`).
pub(crate) fn scrim_player_bottom() -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgba(0x0909_0B00), 0.0),
        linear_color_stop(rgba(0x0909_0BE6), 1.0),
    )
}

/// Subtle obsidian atmospheric top vignette for the Sign-In gate (`rgba(56, 189, 248, 0.06)`).
pub(crate) fn auth_vignette() -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgba(0x38BD_F812), 0.0),
        linear_color_stop(rgba(0x0909_0B00), 0.55),
    )
}

/// Popover elevation shadow (`elevation.shadows.popover`).
pub(crate) fn shadow_popover() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Hsla::from(rgba(0x0000_008C)),
        offset: Point {
            x: px(0.0),
            y: px(16.0),
        },
        blur_radius: px(40.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// Modal elevation shadow (`elevation.shadows.modal`).
pub(crate) fn shadow_modal() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Hsla::from(rgba(0x0000_00B8)),
        offset: Point {
            x: px(0.0),
            y: px(24.0),
        },
        blur_radius: px(64.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// Card hover elevation shadow (`elevation.shadows.cardHover`).
pub(crate) fn shadow_card_hover() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Hsla::from(rgba(0x0000_0073)),
        offset: Point {
            x: px(0.0),
            y: px(12.0),
        },
        blur_radius: px(28.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// Radii helpers aligned to `radiiPx` in `tokens.json`.
pub(crate) const RADIUS_XS: Pixels = px(4.0);
pub(crate) const RADIUS_SM: Pixels = px(6.0);
pub(crate) const RADIUS_MD: Pixels = px(8.0);
pub(crate) const RADIUS_LG: Pixels = px(12.0);
pub(crate) const RADIUS_XL: Pixels = px(16.0);
pub(crate) const RADIUS_FULL: Pixels = px(9999.0);
