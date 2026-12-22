//! Precision Cinema Player scrub timeline with chapter breaks, amber AniSkip
//! intro/outro markers (rendered above played fill), and cropped `176×99` Trickplay previews.

#![forbid(unsafe_code)]

use gpui::{
    AnyElement, Div, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, div, img,
    prelude::*, px, rgba,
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

/// Resolve the sprite sheet URL and tile `(col, row)` for `seconds`.
pub(crate) fn lookup_trickplay_tile(
    sheet: &TrickplaySheet,
    seconds: f64,
) -> Option<TrickplayLookup> {
    if sheet.sprite_urls.is_empty()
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

/// Render the full-width precision scrub timeline with chapter breaks, amber AniSkip
/// segments layered above played fill, and optional floating `176×99` Trickplay preview.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_player_timeline(
    position: f64,
    duration: f64,
    buffered_seconds: f64,
    track_width_px: f32,
    hover_seconds: Option<f64>,
    segments: &[MediaSegment],
    chapters: &[ChapterMark],
    trickplay: Option<&TrickplaySheet>,
    cache: &ImageCache,
    on_seek: impl Fn(f64, &mut gpui::Window, &mut gpui::App) + 'static,
    on_hover: impl Fn(Option<f64>, &mut gpui::Window, &mut gpui::App) + 'static,
) -> Div {
    let safe_dur = duration.max(1.0);
    let track_w = track_width_px.max(200.0);
    let played_ratio = (position / safe_dur).clamp(0.0, 1.0) as f32;
    let buf_ratio =
        ((position + buffered_seconds) / safe_dur).clamp(played_ratio as f64, 1.0) as f32;

    let mut track = div()
        .w_full()
        .h(px(if hover_seconds.is_some() { 6.0 } else { 4.0 }))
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
        )
        .child(
            div()
                .absolute()
                .top(px(0.0))
                .bottom(px(0.0))
                .left(px(0.0))
                .w(px(track_w * played_ratio))
                .bg(THEME.player_progress_fill),
        );

    // AniSkip segments layered ABOVE played progress so they remain visible when scrubbed past.
    for seg in segments {
        if seg.end_seconds > seg.start_seconds {
            let start_x = ((seg.start_seconds / safe_dur).clamp(0.0, 1.0) as f32) * track_w;
            let end_x = ((seg.end_seconds / safe_dur).clamp(0.0, 1.0) as f32) * track_w;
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

    // Subtle 2px chapter breaks along the timeline.
    for chap in chapters {
        if chap.start_seconds > 1.0 && chap.start_seconds < safe_dur {
            let x = ((chap.start_seconds / safe_dur).clamp(0.0, 1.0) as f32) * track_w;
            track = track.child(
                div()
                    .absolute()
                    .top(px(0.0))
                    .bottom(px(0.0))
                    .left(px(x))
                    .w(px(2.0))
                    .bg(THEME.canvas_base),
            );
        }
    }

    let thumb_x = (track_w * played_ratio - 6.0).clamp(0.0, (track_w - 12.0).max(0.0));
    let mut container = div().w_full().relative().flex().flex_col();

    if let Some(hover_s) = hover_seconds {
        let preview_w = 176.0;
        let ratio = (hover_s / safe_dur).clamp(0.0, 1.0) as f32;
        let center_x = track_w * ratio;
        let left_x = (center_x - preview_w / 2.0).clamp(0.0, (track_w - preview_w).max(0.0));
        let chap_title = chapter_at(chapters, hover_s);

        let tile_el: Option<AnyElement> = trickplay
            .and_then(|sheet| lookup_trickplay_tile(sheet, hover_s))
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
            .bg(rgba(0x0909_0BE0))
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
                .child(format_timestamp(hover_s)),
        );
        preview = preview.child(label_pill);
        container = container.child(preview);
    }

    let left_pad = 24.0_f32;
    let on_hover = std::rc::Rc::new(on_hover);
    let on_hover_exit = on_hover.clone();
    let rail = div()
        .id("player-timeline-rail")
        .w_full()
        .h(px(24.0))
        .relative()
        .flex()
        .items_center()
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            let rel_x = (f32::from(ev.position.x) - left_pad).clamp(0.0, track_w);
            let target = (f64::from(rel_x / track_w) * safe_dur).clamp(0.0, safe_dur);
            on_seek(target, window, cx);
        })
        .on_mouse_move(move |ev: &MouseMoveEvent, window, cx| {
            let rel_x = (f32::from(ev.position.x) - left_pad).clamp(0.0, track_w);
            let target = (f64::from(rel_x / track_w) * safe_dur).clamp(0.0, safe_dur);
            on_hover(Some(target), window, cx);
        })
        .on_hover(move |hovered, window, cx| {
            if !*hovered {
                on_hover_exit(None, window, cx);
            }
        })
        .child(track)
        .child(
            div()
                .absolute()
                .left(px(thumb_x))
                .top(px(6.0))
                .w(px(12.0))
                .h(px(12.0))
                .rounded(RADIUS_FULL)
                .bg(THEME.text_primary),
        );

    container.child(rail)
}
