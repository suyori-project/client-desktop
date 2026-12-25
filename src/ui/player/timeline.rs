//! Precision Cinema Player scrub timeline with real rendered element bounds,
//! click-and-drag scrubbing (preview during drag, commit on release), chapter breaks,
//! amber skip-segment markers, unknown-duration guards, and cropped `176×99` Trickplay previews.

#![forbid(unsafe_code)]

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, Bounds, Div, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, Pixels, canvas, div, img, prelude::*, px,
};
use suyori_contracts::suyori::plugin::v1::{ChapterMark, MediaSegment, TrickplaySheet};

use crate::ui::format::format_timestamp;
use crate::ui::image_cache::{CachedImage, ImageCache};
use crate::ui::theme::{RADIUS_FULL, RADIUS_SM, THEME, shadow_popover, tabular_nums};

/// Computed Trickplay tile coordinate for a hover timestamp.
#[derive(Debug, Clone)]
pub(crate) struct TrickplayLookup {
    pub sheet_url: String,
    pub col: u32,
    pub row: u32,
    pub tile_w: u32,
    pub tile_h: u32,
}

/// Map a window-space pointer X coordinate onto `[0.0, 1.0]` using real rendered element bounds.
pub(crate) fn ratio_from_bounds_x(pointer_x: f32, bounds: Bounds<Pixels>) -> Option<f64> {
    let width = f32::from(bounds.size.width);
    let origin_x = f32::from(bounds.origin.x);
    if !pointer_x.is_finite() || !origin_x.is_finite() || !width.is_finite() || width <= 0.0 {
        return None;
    }
    Some(f64::from(((pointer_x - origin_x) / width).clamp(0.0, 1.0)))
}

/// Convert a pointer X coordinate into a clamped playback timestamp using real rail bounds.
///
/// Returns `None` when `duration` is unknown (`<= 0.0` or non-finite) or bounds are invalid.
pub(crate) fn timeline_seconds_from_x(
    pointer_x: f32,
    bounds: Bounds<Pixels>,
    duration: f64,
) -> Option<f64> {
    if !duration.is_finite() || duration <= 0.0 {
        return None;
    }
    let ratio = ratio_from_bounds_x(pointer_x, bounds)?;
    Some((ratio * duration).clamp(0.0, duration))
}

/// Convert a pointer X coordinate into a clamped `[0.0, 100.0]` volume percentage using real bar bounds.
pub(crate) fn volume_from_bounds_x(pointer_x: f32, bounds: Bounds<Pixels>) -> Option<f64> {
    let ratio = ratio_from_bounds_x(pointer_x, bounds)?;
    Some((ratio * 100.0).round().clamp(0.0, 100.0))
}

/// Resolve the sprite sheet URL and tile `(col, row)` for `seconds`.
pub(crate) fn lookup_trickplay_tile(
    sheet: &TrickplaySheet,
    seconds: f64,
) -> Option<TrickplayLookup> {
    if !seconds.is_finite()
        || sheet.sprite_urls.is_empty()
        || sheet.interval_seconds == 0
        || sheet.columns == 0
        || sheet.rows == 0
        || sheet.tile_width == 0
        || sheet.tile_height == 0
    {
        return None;
    }
    let idx = (seconds.max(0.0) / f64::from(sheet.interval_seconds)).floor() as usize;
    let per_sheet = (sheet.columns as usize).saturating_mul(sheet.rows as usize);
    if per_sheet == 0 {
        return None;
    }
    let sheet_idx = (idx / per_sheet).min(sheet.sprite_urls.len().saturating_sub(1));
    let local_idx = idx % per_sheet;
    let row = (local_idx / sheet.columns as usize) as u32;
    let col = (local_idx % sheet.columns as usize) as u32;
    Some(TrickplayLookup {
        sheet_url: sheet.sprite_urls[sheet_idx].clone(),
        col,
        row,
        tile_w: sheet.tile_width,
        tile_h: sheet.tile_height,
    })
}

/// Find the chapter title covering `seconds`, if any.
pub(crate) fn chapter_at(chapters: &[ChapterMark], seconds: f64) -> Option<&str> {
    chapters
        .iter()
        .find(|c| seconds >= c.start_seconds && seconds < c.end_seconds)
        .map(|c| c.title.as_str())
        .filter(|t| !t.is_empty())
}

/// Render the full-width precision scrub timeline with real bounds capture, drag-scrub preview,
/// chapter breaks, amber skip segments layered above played fill, and `176×99` Trickplay previews.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_player_timeline(
    position: f64,
    duration: f64,
    buffered_seconds: f64,
    fallback_width_px: f32,
    hover_seconds: Option<f64>,
    scrub_seconds: Option<f64>,
    timeline_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    segments: &[MediaSegment],
    chapters: &[ChapterMark],
    trickplay: Option<&TrickplaySheet>,
    cache: &ImageCache,
    on_scrub_start: impl Fn(f64, &mut gpui::Window, &mut gpui::App) + 'static,
    on_scrub_commit: impl Fn(f64, &mut gpui::Window, &mut gpui::App) + 'static,
    on_hover: impl Fn(Option<f64>, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let has_duration = duration.is_finite() && duration > 0.0;
    let track_w = timeline_bounds
        .get()
        .map(|b| f32::from(b.size.width))
        .filter(|&w| w.is_finite() && w > 1.0)
        .unwrap_or_else(|| fallback_width_px.max(200.0));

    let display_pos = scrub_seconds.unwrap_or(position);
    let safe_pos = if display_pos.is_finite() && display_pos > 0.0 {
        display_pos
    } else {
        0.0
    };
    let safe_buf = if buffered_seconds.is_finite() && buffered_seconds > 0.0 {
        buffered_seconds
    } else {
        0.0
    };

    let (played_ratio, buf_ratio) = if has_duration {
        let played = (safe_pos / duration).clamp(0.0, 1.0);
        let base_pos = if position.is_finite() && position > 0.0 {
            position
        } else {
            0.0
        };
        let buf = ((base_pos + safe_buf) / duration).clamp(played, 1.0);
        (played as f32, buf as f32)
    } else {
        (0.0_f32, 0.0_f32)
    };

    let active_preview = scrub_seconds.or(hover_seconds).filter(|_| has_duration);
    let is_scrubbing = scrub_seconds.is_some();
    let track_h = if active_preview.is_some() || is_scrubbing {
        6.0
    } else {
        4.0
    };

    let mut track = div()
        .w_full()
        .h(px(track_h))
        .rounded(RADIUS_FULL)
        .bg(THEME.player_progress_track)
        .relative()
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(px(0.0))
                .w(px(track_w * buf_ratio))
                .bg(THEME.player_progress_buffer),
        );

    if has_duration {
        // Skip segments sit BELOW played fill so unplayed windows glow amber while
        // played playback progress remains unmistakably visible in crisp white.
        for seg in segments {
            if seg.end_seconds > seg.start_seconds {
                let start_x = ((seg.start_seconds / duration).clamp(0.0, 1.0) as f32) * track_w;
                let end_x = ((seg.end_seconds / duration).clamp(0.0, 1.0) as f32) * track_w;
                let seg_w = (end_x - start_x).max(3.0);
                track = track.child(
                    div()
                        .absolute()
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .left(px(start_x))
                        .w(px(seg_w))
                        .bg(THEME.player_skip_segment),
                );
            }
        }
    }

    track = track.child(
        div()
            .absolute()
            .top(px(0.0))
            .bottom(px(0.0))
            .left(px(0.0))
            .w(px(track_w * played_ratio))
            .bg(THEME.player_progress_fill),
    );

    if has_duration {
        let marker = |x: f32, color: gpui::Rgba| {
            div()
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(px(x))
                .w(px(2.0))
                .bg(color)
        };
        // Subtle 2px amber boundary markers keep passed skip segments discoverable
        // without obscuring white played progress.
        for seg in segments {
            if seg.end_seconds > seg.start_seconds {
                let start_x = ((seg.start_seconds / duration).clamp(0.0, 1.0) as f32) * track_w;
                let end_x = ((seg.end_seconds / duration).clamp(0.0, 1.0) as f32) * track_w;
                if start_x > 1.0 {
                    track = track.child(marker(start_x, THEME.player_skip_segment));
                }
                if end_x < track_w - 1.0 {
                    track = track.child(marker(end_x, THEME.player_skip_segment));
                }
            }
        }

        // Subtle 2px chapter breaks along the timeline.
        for chap in chapters {
            if chap.start_seconds > 1.0 && chap.start_seconds < duration {
                let x = ((chap.start_seconds / duration).clamp(0.0, 1.0) as f32) * track_w;
                track = track.child(marker(x, THEME.canvas_base));
            }
        }
    }

    let thumb_size = if is_scrubbing { 14.0_f32 } else { 12.0_f32 };
    let thumb_x =
        (track_w * played_ratio - thumb_size / 2.0).clamp(0.0, (track_w - thumb_size).max(0.0));
    let thumb_top = (24.0 - thumb_size) / 2.0;

    let mut container = div().w_full().relative().flex().flex_col();

    if let Some(preview_s) = active_preview {
        let preview_w = 176.0;
        let ratio = (preview_s / duration).clamp(0.0, 1.0) as f32;
        let center_x = track_w * ratio;
        let left_x = (center_x - preview_w / 2.0).clamp(0.0, (track_w - preview_w).max(0.0));
        let chap_title = chapter_at(chapters, preview_s);

        let tile_el: Option<AnyElement> = trickplay
            .and_then(|sheet| lookup_trickplay_tile(sheet, preview_s))
            .and_then(|lk| {
                match cache.get_or_load_tile(&lk.sheet_url, lk.col, lk.row, lk.tile_w, lk.tile_h) {
                    CachedImage::Ready(render_img) => Some(
                        div()
                            .w(px(preview_w))
                            .h(px(99.0))
                            .rounded(RADIUS_SM)
                            .overflow_hidden()
                            .border_1()
                            .border_color(THEME.border_default)
                            .shadow(shadow_popover())
                            .bg(THEME.canvas_base)
                            .child(img(render_img).size_full().object_fit(ObjectFit::Cover))
                            .into_any_element(),
                    ),
                    _ => None,
                }
            });

        let mut preview = div()
            .absolute()
            .bottom(px(30.0))
            .left(px(left_x))
            .w(px(preview_w))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.0));
        if let Some(tile) = tile_el {
            preview = preview.child(tile);
        }
        let mut label_pill = div()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(RADIUS_SM)
            .bg(THEME.surface_frosted_modal)
            .border_1()
            .border_color(THEME.border_subtle)
            .flex()
            .flex_col()
            .items_center()
            .gap(px(1.0));
        if let Some(chap) = chap_title {
            label_pill = label_pill.child(
                div()
                    .text_size(px(11.0))
                    .text_color(THEME.text_secondary)
                    .child(chap.to_owned()),
            );
        }
        label_pill = label_pill.child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .font_features(tabular_nums())
                .text_color(THEME.text_primary)
                .child(format_timestamp(preview_s)),
        );
        preview = preview.child(label_pill);
        container = container.child(preview);
    }

    let bounds_paint = timeline_bounds.clone();
    let bounds_down = timeline_bounds.clone();
    let bounds_up = timeline_bounds.clone();
    let bounds_move = timeline_bounds;
    let on_hover = Rc::new(on_hover);
    let on_hover_exit = on_hover.clone();

    let mut rail = div()
        .id("player-timeline-rail")
        .w_full()
        .h(px(24.0))
        .relative()
        .flex()
        .items_center()
        .when(has_duration, |d| d.cursor_pointer())
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            if let Some(bounds) = bounds_down.get()
                && let Some(target) =
                    timeline_seconds_from_x(f32::from(ev.position.x), bounds, duration)
            {
                on_scrub_start(target, window, cx);
            }
        })
        .on_mouse_up(MouseButton::Left, move |ev: &MouseUpEvent, window, cx| {
            cx.stop_propagation();
            if let Some(bounds) = bounds_up.get()
                && let Some(target) =
                    timeline_seconds_from_x(f32::from(ev.position.x), bounds, duration)
            {
                on_scrub_commit(target, window, cx);
            }
        })
        .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
            if let Some(bounds) = bounds_move.get()
                && let Some(target) =
                    timeline_seconds_from_x(f32::from(ev.position.x), bounds, duration)
            {
                on_hover(Some(target), window, cx);
            }
        })
        .on_hover(move |hovered, window, cx| {
            if !*hovered {
                on_hover_exit(None, window, cx);
            }
        })
        .child(
            canvas(
                move |bounds, _, _| {
                    bounds_paint.set(Some(bounds));
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0(),
        )
        .child(track);

    if has_duration {
        rail = rail.child(
            div()
                .absolute()
                .left(px(thumb_x))
                .top(px(thumb_top))
                .w(px(thumb_size))
                .h(px(thumb_size))
                .rounded(RADIUS_FULL)
                .bg(THEME.text_primary),
        );
    }

    container.child(rail)
}
