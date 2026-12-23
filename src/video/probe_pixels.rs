//! Pixel-level verification checks for GPUI + `libmpv` composited RGBA frames.

#![forbid(unsafe_code)]

use image::RgbaImage;

/// Opaque corner marker accent (`#1FCAB9`).
pub(crate) const ACCENT_RGB: [u8; 3] = [31, 202, 185];

/// Pixel bounds `(x0, y0, x1, y1)` of the semi-transparent GPUI HUD alpha-blend patch.
/// Placed in the middle-right region of the video viewport so it overlaps live moving video.
pub(crate) fn alpha_overlay_rect(image: &RgbaImage) -> (u32, u32, u32, u32) {
    let w = image.width();
    let h = image.height();
    let x0 = (w * 60 / 100).min(w.saturating_sub(16));
    let y0 = (h * 42 / 100).min(h.saturating_sub(16));
    let x1 = (x0 + (w * 18 / 100).max(40)).min(w);
    let y1 = (y0 + (h * 14 / 100).max(24)).min(h);
    (x0, y0, x1, y1)
}

/// Verify the fixed top-left GPUI opaque accent marker is present in the composited frame.
pub(crate) fn has_corner_marker(image: &RgbaImage) -> bool {
    if image.width() < 240 || image.height() < 160 {
        return false;
    }
    let near = |px: &[u8; 4]| {
        px[0].abs_diff(ACCENT_RGB[0]) <= 6
            && px[1].abs_diff(ACCENT_RGB[1]) <= 6
            && px[2].abs_diff(ACCENT_RGB[2]) <= 6
            && px[3] >= 248
    };
    (2..=6).all(|y| (2..=16).filter(|&x| near(&image.get_pixel(x, y).0)).count() >= 12)
}

/// Verify that pixels inside the semi-transparent GPUI HUD patch carry a clear teal alpha tint
/// over the greyscale video (proving GPUI composited above the video, not behind a child window).
pub(crate) fn has_alpha_tinted_overlay(image: &RgbaImage, rect: (u32, u32, u32, u32)) -> bool {
    let (x0, y0, x1, y1) = rect;
    let mut tinted = 0usize;
    for y in (y0 + 4)..y1.saturating_sub(4) {
        for x in (x0 + 4)..x1.saturating_sub(4) {
            let [r, g, b, _] = image.get_pixel(x, y).0;
            if g.saturating_sub(r) >= 40 && b.saturating_sub(r) >= 35 {
                tinted += 1;
            }
        }
    }
    tinted >= 200
}

/// Count moving pixels inside the semi-transparent GPUI HUD patch across two frames.
/// Pixels must stay teal-tinted AND change luminance as the video advances underneath.
pub(crate) fn alpha_overlay_moving_pixels(
    a: &RgbaImage,
    b: &RgbaImage,
    rect: (u32, u32, u32, u32),
) -> usize {
    if a.dimensions() != b.dimensions() {
        return 0;
    }
    let (x0, y0, x1, y1) = rect;
    let mut count = 0usize;
    for y in (y0 + 4)..y1.saturating_sub(4) {
        for x in (x0 + 4)..x1.saturating_sub(4) {
            let pa = a.get_pixel(x, y).0;
            let pb = b.get_pixel(x, y).0;
            let tinted_a = pa[1].saturating_sub(pa[0]) >= 35 && pa[2].saturating_sub(pa[0]) >= 30;
            let tinted_b = pb[1].saturating_sub(pb[0]) >= 35 && pb[2].saturating_sub(pb[0]) >= 30;
            if tinted_a && tinted_b && pa[1].abs_diff(pb[1]) > 10 {
                count += 1;
            }
        }
    }
    count
}

/// Compare luminance changes in the middle third of the frame outside the alpha overlay patch.
pub(crate) fn moving_pixels(a: &RgbaImage, b: &RgbaImage, exclude: (u32, u32, u32, u32)) -> usize {
    if a.dimensions() != b.dimensions() {
        return 0;
    }
    let (w, h) = a.dimensions();
    let (ex0, ey0, ex1, ey1) = exclude;
    let mut count = 0usize;
    for y in (h / 3)..(2 * h / 3) {
        for x in 0..w {
            if x >= ex0 && x < ex1 && y >= ey0 && y < ey1 {
                continue;
            }
            let pa = a.get_pixel(x, y).0;
            let pb = b.get_pixel(x, y).0;
            if pa[1].abs_diff(pb[1]) > 20 {
                count += 1;
            }
        }
    }
    count
}

/// Count magenta ASS cue pixels removed from the top third when subtitles toggle off.
pub(crate) fn removed_cue_pixels(a: &RgbaImage, b: &RgbaImage) -> usize {
    if a.dimensions() != b.dimensions() {
        return 0;
    }
    let (w, h) = a.dimensions();
    let magenta = |p: [u8; 4]| p[0] > 190 && p[1] < 70 && p[2] > 190;
    let mut count = 0usize;
    for y in 0..(h / 3) {
        for x in 0..w {
            if magenta(a.get_pixel(x, y).0) && !magenta(b.get_pixel(x, y).0) {
                count += 1;
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn verifies_corner_marker_and_semi_transparent_overlay_blending() {
        let mut a = RgbaImage::from_pixel(320, 180, Rgba([40, 40, 40, 255]));
        let mut b = RgbaImage::from_pixel(320, 180, Rgba([160, 160, 160, 255]));

        for img in [&mut a, &mut b] {
            for y in 0..12 {
                for x in 0..32 {
                    img.put_pixel(
                        x,
                        y,
                        Rgba([ACCENT_RGB[0], ACCENT_RGB[1], ACCENT_RGB[2], 255]),
                    );
                }
            }
        }
        assert!(has_corner_marker(&a));

        let rect = alpha_overlay_rect(&a);
        assert!(!has_alpha_tinted_overlay(&a, rect));

        let blend = |bg: u8| {
            let ch = |fg: u8| ((u16::from(fg) + u16::from(bg)) / 2) as u8;
            Rgba([ch(ACCENT_RGB[0]), ch(ACCENT_RGB[1]), ch(ACCENT_RGB[2]), 255])
        };
        for y in rect.1..rect.3 {
            for x in rect.0..rect.2 {
                a.put_pixel(x, y, blend(40));
                b.put_pixel(x, y, blend(160));
            }
        }

        assert!(has_alpha_tinted_overlay(&a, rect));
        assert!(alpha_overlay_moving_pixels(&a, &b, rect) > 40);
        assert_eq!(alpha_overlay_moving_pixels(&a, &a, rect), 0);
        assert!(moving_pixels(&a, &b, rect) > 120);
    }
}
